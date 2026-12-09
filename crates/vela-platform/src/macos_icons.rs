//! Native macOS application icon extraction via NSWorkspace, cached in memory.
use objc2::AnyThread as _;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSCalibratedRGBColorSpace, NSCompositingOperation,
    NSGraphicsContext, NSWorkspace,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
};

type IconCache = HashMap<String, Option<Arc<[u8]>>>;

fn cache() -> &'static Mutex<IconCache> {
    static CACHE: OnceLock<Mutex<IconCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns a cached 48x48 Retina PNG icon for a macOS process or bundle.
pub fn process_icon_png(process: &str, process_path: &str) -> Option<Arc<[u8]>> {
    let key = if !process_path.is_empty() {
        process_path.to_owned()
    } else if !process.is_empty() {
        process.to_owned()
    } else {
        return None;
    };
    if let Ok(guard) = cache().lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.clone();
    }
    let resolved = resolve_icon_target(process, process_path);
    let png = resolved
        .as_deref()
        .and_then(render_icon_png)
        .map(Arc::<[u8]>::from);
    if let Ok(mut guard) = cache().lock() {
        if guard.len() > 256 {
            guard.clear();
        }
        guard.insert(key, png.clone());
    }
    png
}

fn app_bundle_root(path: &str) -> Option<&str> {
    if let Some(index) = path.find(".app/") {
        return Some(&path[..index + 4]);
    }
    path.ends_with(".app").then_some(path)
}

fn resolve_icon_target(process: &str, process_path: &str) -> Option<String> {
    if !process_path.is_empty() {
        if let Some(bundle) = app_bundle_root(process_path)
            && Path::new(bundle).exists()
        {
            return Some(bundle.to_owned());
        }
        if Path::new(process_path).exists() {
            return Some(process_path.to_owned());
        }
    }
    let trimmed = process.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .split(" Helper")
        .next()
        .unwrap_or(trimmed)
        .split(" (")
        .next()
        .unwrap_or(trimmed)
        .trim();
    if matches!(
        base.to_ascii_lowercase().as_str(),
        "cargo"
            | "curl"
            | "codex"
            | "node"
            | "npm"
            | "pnpm"
            | "python"
            | "python3"
            | "git"
            | "ssh"
            | "zsh"
            | "bash"
            | "sh"
            | "go"
            | "rustc"
            | "uv"
            | "brew"
            | "wget"
            | "claude"
    ) {
        let terminal = "/System/Applications/Utilities/Terminal.app";
        if Path::new(terminal).exists() {
            return Some(terminal.to_owned());
        }
    }
    let candidates: &[&str] = match base {
        "Code" | "Electron" => &["Visual Studio Code", "Cursor"],
        "Monitor" => &["Activity Monitor"],
        "System" | "Software Update" => &["System Settings"],
        "Chrome" => &["Google Chrome"],
        "Lark" => &["Lark", "Feishu"],
        "Feishu" => &["Feishu", "Lark"],
        other => &[other],
    };
    let home = std::env::var("HOME").ok();
    for candidate in candidates {
        let mut roots = vec![
            format!("/Applications/{candidate}.app"),
            format!("/System/Applications/{candidate}.app"),
            format!("/System/Applications/Utilities/{candidate}.app"),
            format!("/System/Library/CoreServices/{candidate}.app"),
        ];
        if let Some(home) = &home {
            roots.push(format!("{home}/Applications/{candidate}.app"));
        }
        for path in roots {
            if Path::new(&path).exists() {
                return Some(path);
            }
        }
    }
    None
}

fn render_icon_png(path: &str) -> Option<Vec<u8>> {
    let workspace = NSWorkspace::sharedWorkspace();
    let image = workspace.iconForFile(&NSString::from_str(path));
    let px_size: isize = 48;
    // SAFETY: `planes` is null so AppKit allocates and owns the RGBA buffer safely.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px_size,
            px_size,
            8,
            4,
            true,
            false,
            NSCalibratedRGBColorSpace,
            0,
            0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    image.drawInRect_fromRect_operation_fraction(
        NSRect::new(
            NSPoint::new(0., 0.),
            NSSize::new(px_size as f64, px_size as f64),
        ),
        NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.)),
        NSCompositingOperation::Copy,
        1.0,
    );
    NSGraphicsContext::restoreGraphicsState_class();
    let props = NSDictionary::new();
    // SAFETY: `props` is a valid empty dictionary and `rep` is a valid RGBA bitmap.
    let data =
        unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) }?;
    Some(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_outermost_app_bundle_for_helper_processes() {
        let helper = "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/130/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
        assert_eq!(
            app_bundle_root(helper),
            Some("/Applications/Google Chrome.app")
        );
        assert_eq!(
            app_bundle_root("/System/Applications/Safari.app"),
            Some("/System/Applications/Safari.app")
        );
        assert_eq!(app_bundle_root("/usr/bin/curl"), None);
    }
}
