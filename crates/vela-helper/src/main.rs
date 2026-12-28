//! Privileged macOS LaunchDaemon (`dev.vela.helper`) that launches the approved `concord`
//! binary with root privileges for TUN Mode while enforcing SHA-256 verification and loopback-only
//! authenticated control channels.

#[cfg(unix)]
mod unix {
    use std::{
        fs,
        io::{BufRead as _, BufReader, Read as _, Write as _},
        os::unix::{
            fs::PermissionsExt as _,
            net::{UnixListener, UnixStream},
        },
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        sync::{Arc, Mutex},
        thread,
        time::{Duration, Instant},
    };
    use vela_helper::{
        HELPER_BIN_PATH, HELPER_CORE_PATH, HELPER_CORE_SHA_PATH, HELPER_ID, HELPER_PLIST_PATH,
        HELPER_RUNTIME_CONFIG, HELPER_RUNTIME_DIR, HELPER_SOCKET_PATH, HELPER_SUPPORT_DIR,
        HELPER_VERSION, HelperRequest, HelperResponse, LEGACY_PLIST_PATH, MAX_REQUEST_BYTES,
        file_sha256_hex, validate_loopback_controller, validate_session_token,
    };

    struct ActiveRun {
        child: Child,
        token: String,
        generation: u64,
        controller_addr: String,
        secret: String,
    }

    #[derive(Default)]
    struct State {
        generation: u64,
        active: Option<ActiveRun>,
    }

    impl State {
        fn refresh_child(&mut self) {
            if let Some(active) = &mut self.active
                && let Ok(Some(_)) = active.child.try_wait()
            {
                self.active = None;
            }
        }

        fn stop_active(&mut self) {
            if let Some(mut active) = self.active.take() {
                terminate_child(&mut active.child);
            }
        }
    }

    fn terminate_child(child: &mut Child) {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        let pid = child.id().to_string();
        let _ = Command::new("/bin/kill")
            .args(["-TERM", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(40));
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    fn approved_core_sha256() -> Result<String, String> {
        let recorded = fs::read_to_string(HELPER_CORE_SHA_PATH)
            .map_err(|_| "approved concord digest is missing".to_owned())?
            .trim()
            .to_ascii_lowercase();
        if recorded.len() != 64 || !recorded.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("approved concord digest is malformed".into());
        }
        let actual = file_sha256_hex(Path::new(HELPER_CORE_PATH))
            .map_err(|_| "approved concord binary is missing".to_owned())?;
        if actual != recorded {
            return Err("approved concord binary failed SHA-256 verification".into());
        }
        Ok(actual)
    }

    fn write_staged_config(
        config_yaml: &str,
        controller_addr: &str,
        secret: &str,
    ) -> Result<PathBuf, String> {
        let mut doc: serde_json::Value = serde_json::from_str(config_yaml)
            .map_err(|_| "staged TUN configuration must be valid JSON/YAML object".to_owned())?;
        let map = doc
            .as_object_mut()
            .ok_or_else(|| "staged TUN configuration must be a mapping".to_owned())?;
        for forbidden in [
            "external-controller-tls",
            "external-controller-unix",
            "external-controller-pipe",
            "external-ui",
            "external-ui-url",
        ] {
            map.remove(forbidden);
        }
        map.insert(
            "external-controller".into(),
            serde_json::Value::String(controller_addr.to_owned()),
        );
        map.insert(
            "secret".into(),
            serde_json::Value::String(secret.to_owned()),
        );

        fs::create_dir_all(HELPER_RUNTIME_DIR)
            .map_err(|e| format!("could not create runtime directory: {e}"))?;
        let _ = fs::set_permissions(HELPER_RUNTIME_DIR, fs::Permissions::from_mode(0o700));
        let target = PathBuf::from(HELPER_RUNTIME_CONFIG);
        let tmp = PathBuf::from(format!("{HELPER_RUNTIME_CONFIG}.tmp"));
        let encoded = serde_json::to_vec_pretty(&doc)
            .map_err(|e| format!("could not encode staged configuration: {e}"))?;
        fs::write(&tmp, encoded).map_err(|e| format!("could not write staged config: {e}"))?;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        fs::rename(&tmp, &target).map_err(|e| format!("could not install staged config: {e}"))?;
        Ok(target)
    }

    fn handle_request(state: &Arc<Mutex<State>>, req: HelperRequest) -> HelperResponse {
        let Ok(mut guard) = state.lock() else {
            return HelperResponse::err("helper state lock poisoned");
        };
        guard.refresh_child();

        match req {
            HelperRequest::Status => {
                let core_sha256 = approved_core_sha256().ok();
                let (running, generation, pid) = match &guard.active {
                    Some(a) => (true, a.generation, Some(a.child.id())),
                    None => (false, guard.generation, None),
                };
                HelperResponse {
                    ok: true,
                    version: Some(HELPER_VERSION.to_owned()),
                    core_sha256,
                    running,
                    generation,
                    pid,
                    ..Default::default()
                }
            }
            HelperRequest::Start {
                token,
                home_dir,
                config_yaml,
                controller_addr,
                secret,
            } => {
                if let Err(e) = validate_session_token(&token) {
                    return HelperResponse::err(e);
                }
                if let Err(e) = validate_session_token(&secret) {
                    return HelperResponse::err(format!("invalid controller secret: {e}"));
                }
                let Ok(addr) = validate_loopback_controller(&controller_addr) else {
                    return HelperResponse::err(
                        "controller address must be 127.0.0.1:<port>=1024+",
                    );
                };
                let canonical_home = match fs::canonicalize(&home_dir) {
                    Ok(p) if p.is_dir() => p,
                    _ => return HelperResponse::err("home_dir must be an existing directory"),
                };
                let core_sha256 = match approved_core_sha256() {
                    Ok(sha) => sha,
                    Err(e) => return HelperResponse::err(e),
                };
                let staged = match write_staged_config(&config_yaml, &addr.to_string(), &secret) {
                    Ok(p) => p,
                    Err(e) => return HelperResponse::err(e),
                };

                guard.stop_active();
                guard.generation = guard.generation.saturating_add(1);
                let generation = guard.generation;

                let child = match Command::new(HELPER_CORE_PATH)
                    .arg("run")
                    .arg("-d")
                    .arg(&canonical_home)
                    .arg("-f")
                    .arg(&staged)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(child) => child,
                    Err(e) => return HelperResponse::err(format!("failed to start concord: {e}")),
                };
                let pid = child.id();
                guard.active = Some(ActiveRun {
                    child,
                    token,
                    generation,
                    controller_addr: addr.to_string(),
                    secret,
                });
                HelperResponse {
                    ok: true,
                    version: Some(HELPER_VERSION.to_owned()),
                    core_sha256: Some(core_sha256),
                    running: true,
                    generation,
                    pid: Some(pid),
                    config_path: Some(staged.to_string_lossy().into_owned()),
                    error: None,
                }
            }
            HelperRequest::Stage {
                token,
                generation,
                config_yaml,
            } => {
                let Some(active) = &guard.active else {
                    return HelperResponse::err("no active TUN session");
                };
                if active.token != token || active.generation != generation {
                    return HelperResponse::err("stale or unauthorized TUN session");
                }
                match write_staged_config(&config_yaml, &active.controller_addr, &active.secret) {
                    Ok(staged) => HelperResponse {
                        ok: true,
                        running: true,
                        generation,
                        config_path: Some(staged.to_string_lossy().into_owned()),
                        ..Default::default()
                    },
                    Err(e) => HelperResponse::err(e),
                }
            }
            HelperRequest::Stop { token, generation } => {
                let Some(active) = &guard.active else {
                    return HelperResponse {
                        ok: true,
                        running: false,
                        generation: guard.generation,
                        ..Default::default()
                    };
                };
                if active.token != token {
                    return HelperResponse::err("unauthorized stop request");
                }
                if let Some(expected_gen) = generation
                    && active.generation != expected_gen
                {
                    return HelperResponse {
                        ok: true,
                        running: true,
                        generation: active.generation,
                        ..Default::default()
                    };
                }
                guard.stop_active();
                HelperResponse {
                    ok: true,
                    running: false,
                    generation: guard.generation,
                    ..Default::default()
                }
            }
        }
    }

    fn handle_client(stream: UnixStream, state: Arc<Mutex<State>>) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let read_res = (&mut reader)
            .take(MAX_REQUEST_BYTES as u64 + 1)
            .read_line(&mut line);
        let response = match read_res {
            Ok(0) => return,
            Ok(n) if n > MAX_REQUEST_BYTES => HelperResponse::err("request exceeds size limit"),
            Ok(_) => match serde_json::from_str::<HelperRequest>(line.trim()) {
                Ok(req) => handle_request(&state, req),
                Err(e) => HelperResponse::err(format!("invalid helper request: {e}")),
            },
            Err(e) => HelperResponse::err(format!("read error: {e}")),
        };
        let mut writer = reader.into_inner();
        if let Ok(mut encoded) = serde_json::to_vec(&response) {
            encoded.push(b'\n');
            let _ = writer.write_all(&encoded);
            let _ = writer.flush();
        }
    }

    fn run_daemon() -> Result<(), String> {
        let sock = Path::new(HELPER_SOCKET_PATH);
        if sock.exists() {
            let _ = fs::remove_file(sock);
        }
        let listener = UnixListener::bind(sock)
            .map_err(|e| format!("could not bind {HELPER_SOCKET_PATH}: {e}"))?;
        fs::set_permissions(sock, fs::Permissions::from_mode(0o666))
            .map_err(|e| format!("could not chmod {HELPER_SOCKET_PATH}: {e}"))?;

        let state = Arc::new(Mutex::new(State::default()));
        for incoming in listener.incoming() {
            match incoming {
                Ok(stream) => {
                    let state = Arc::clone(&state);
                    thread::spawn(move || handle_client(stream, state));
                }
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
        Ok(())
    }

    fn cleanup_legacy_service() {
        let legacy = Path::new(LEGACY_PLIST_PATH);
        if legacy.exists() {
            let _ = Command::new("/bin/launchctl")
                .args(["bootout", "system", LEGACY_PLIST_PATH])
                .status();
            let _ = fs::remove_file(legacy);
        }
    }

    fn run_install(core_source: &Path) -> Result<(), String> {
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("cannot locate vela-helper binary: {e}"))?;
        if !core_source.is_file() {
            return Err(format!(
                "concord binary not found at {}",
                core_source.display()
            ));
        }

        // Stop any existing daemon (and legacy 1.x service) cleanly before replacing binaries.
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", "system", HELPER_PLIST_PATH])
            .status();
        cleanup_legacy_service();

        fs::create_dir_all("/Library/PrivilegedHelperTools")
            .map_err(|e| format!("mkdir PrivilegedHelperTools: {e}"))?;
        fs::create_dir_all(HELPER_SUPPORT_DIR)
            .map_err(|e| format!("mkdir {HELPER_SUPPORT_DIR}: {e}"))?;
        fs::create_dir_all(HELPER_RUNTIME_DIR)
            .map_err(|e| format!("mkdir {HELPER_RUNTIME_DIR}: {e}"))?;

        // Install helper binary
        let helper_tmp = format!("{HELPER_BIN_PATH}.tmp");
        fs::copy(&current_exe, &helper_tmp).map_err(|e| format!("copy helper binary: {e}"))?;
        fs::set_permissions(&helper_tmp, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod helper binary: {e}"))?;
        fs::rename(&helper_tmp, HELPER_BIN_PATH)
            .map_err(|e| format!("install helper binary: {e}"))?;

        // Install approved concord binary + digest
        let core_tmp = format!("{HELPER_CORE_PATH}.tmp");
        fs::copy(core_source, &core_tmp).map_err(|e| format!("copy concord binary: {e}"))?;
        fs::set_permissions(&core_tmp, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod concord binary: {e}"))?;
        let digest = file_sha256_hex(Path::new(&core_tmp))
            .map_err(|e| format!("hash concord binary: {e}"))?;
        fs::rename(&core_tmp, HELPER_CORE_PATH)
            .map_err(|e| format!("install concord binary: {e}"))?;
        fs::write(HELPER_CORE_SHA_PATH, format!("{digest}\n"))
            .map_err(|e| format!("write concord sha256: {e}"))?;
        fs::set_permissions(HELPER_CORE_SHA_PATH, fs::Permissions::from_mode(0o644))
            .map_err(|e| format!("chmod concord sha256: {e}"))?;

        // Write LaunchDaemon plist
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{HELPER_ID}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{HELPER_BIN_PATH}</string>
        <string>daemon</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
</dict>
</plist>
"#
        );
        fs::write(HELPER_PLIST_PATH, plist)
            .map_err(|e| format!("write LaunchDaemon plist: {e}"))?;
        fs::set_permissions(HELPER_PLIST_PATH, fs::Permissions::from_mode(0o644))
            .map_err(|e| format!("chmod LaunchDaemon plist: {e}"))?;

        let status = Command::new("/bin/launchctl")
            .args(["bootstrap", "system", HELPER_PLIST_PATH])
            .status()
            .map_err(|e| format!("launchctl bootstrap failed: {e}"))?;
        if !status.success() {
            return Err("launchctl bootstrap returned non-zero status".into());
        }
        Ok(())
    }

    fn run_uninstall() -> Result<(), String> {
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", "system", HELPER_PLIST_PATH])
            .status();
        cleanup_legacy_service();
        let _ = fs::remove_file(HELPER_PLIST_PATH);
        let _ = fs::remove_file(HELPER_BIN_PATH);
        let _ = fs::remove_file(HELPER_SOCKET_PATH);
        let _ = fs::remove_dir_all(HELPER_SUPPORT_DIR);
        Ok(())
    }

    pub fn entry() -> Result<(), String> {
        let args: Vec<String> = std::env::args().collect();
        match args.get(1).map(String::as_str) {
            Some("daemon") => run_daemon(),
            Some("install") => {
                let mut core: Option<PathBuf> = None;
                let mut i = 2;
                while i < args.len() {
                    if args[i] == "--core" && i + 1 < args.len() {
                        core = Some(PathBuf::from(&args[i + 1]));
                        i += 2;
                    } else {
                        return Err(format!("unexpected argument: {}", args[i]));
                    }
                }
                let core = core.ok_or_else(|| "install requires --core <path>".to_owned())?;
                run_install(&core)
            }
            Some("uninstall") => run_uninstall(),
            Some("--version") | Some("-V") => {
                println!("vela-helper {HELPER_VERSION}");
                Ok(())
            }
            _ => {
                Err("usage: vela-helper <daemon|install --core <path>|uninstall|--version>".into())
            }
        }
    }
}

fn main() {
    #[cfg(unix)]
    if let Err(err) = unix::entry() {
        eprintln!("vela-helper: {err}");
        std::process::exit(1);
    }
    #[cfg(not(unix))]
    {
        eprintln!("vela-helper is only supported on Unix platforms");
        std::process::exit(1);
    }
}
