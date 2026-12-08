use boa_engine::{
    Context, JsResult, JsValue, NativeFunction, Script, Source, error::EngineError, js_string,
    object::ObjectInitializer, property::Attribute,
};
use gale_domain::{DiagnosticLevel, GaleError, ProfileDiagnostic, ProfileDocument};
use serde_json::Value;
use std::{
    cell::RefCell,
    future::Future,
    task::{Context as PollContext, Poll, Waker},
    time::{Duration, Instant},
};

const MAX_SCRIPT_BYTES: usize = 256 * 1024;
const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONSOLE_LINES: usize = 40;
type Console = RefCell<Vec<(DiagnosticLevel, String)>>;

// Run serialization in the same VM budget as main. Check sparse arrays,
// nesting and total size before encoding the result back into Rust data.
const INVOKE: &str = r#"
(() => {
if (typeof main !== "function") throw new TypeError("Define main(config, profileName)");
const result = main(__galeConfig, __galeProfileName);
if (!result || typeof result !== "object" || Array.isArray(result) ||
    typeof result.then === "function") {
    throw new TypeError("main must return a configuration object");
}
let entries = 0;
let textLength = 0;
const depths = new WeakMap();
return JSON.stringify(result, function (key, value) {
    const depth = (depths.get(this) || 0) + 1;
    textLength += key.length + (typeof value === "string" ? value.length : 0);
    if (++entries > 150000 || depth > 64 || textLength > 8000000 ||
        (Array.isArray(value) && value.length > 150000)) {
        throw new RangeError("Override output is too large");
    }
    if (value && typeof value === "object") depths.set(value, depth);
    return value;
});
})()
"#;

pub(crate) fn apply(
    value: &mut Value,
    name: &str,
    source: &str,
    document: ProfileDocument,
    diagnostics: &mut Vec<ProfileDiagnostic>,
) -> Result<(), GaleError> {
    if source.trim().is_empty() {
        return Ok(());
    }
    let mut context = Context::builder()
        .can_block(false)
        .build()
        .map_err(|_| GaleError::Configuration("cannot initialize JavaScript engine".into()))?;
    let result = run(value, name, source, &mut context);
    if let Some(console) = context.remove_data::<Console>() {
        diagnostics.extend(console.into_inner().into_iter().map(|(level, message)| {
            ProfileDiagnostic {
                document: Some(document),
                level,
                position: None,
                message,
            }
        }));
    }
    match result {
        Ok(result) => {
            *value = result;
            Ok(())
        }
        Err(message) => {
            diagnostics.push(ProfileDiagnostic {
                document: Some(document),
                level: DiagnosticLevel::Error,
                position: None,
                message,
            });
            Err(GaleError::Configuration(
                "JavaScript override failed".into(),
            ))
        }
    }
}

fn run(value: &Value, name: &str, source: &str, context: &mut Context) -> Result<Value, String> {
    if source.len() > MAX_SCRIPT_BYTES {
        return Err("JavaScript override is too large".into());
    }
    context
        .runtime_limits_mut()
        .set_loop_iteration_limit(100_000);
    context.runtime_limits_mut().set_recursion_limit(96);
    context.runtime_limits_mut().set_stack_size_limit(8192);
    context.insert_data(Console::default());
    let mut console = ObjectInitializer::new(context);
    for (binding, level) in [
        ("log", DiagnosticLevel::Info),
        ("info", DiagnosticLevel::Info),
        ("warn", DiagnosticLevel::Warning),
        ("error", DiagnosticLevel::Warning),
    ] {
        console.function(
            NativeFunction::from_copy_closure(move |_, arguments, context| {
                console_line(level, arguments, context)
            }),
            js_string!(binding),
            1,
        );
    }
    let console = console.build();
    context
        .register_global_property(js_string!("console"), console, Attribute::empty())
        .map_err(js_message)?;
    let input = JsValue::from_json(value, context).map_err(js_message)?;
    context
        .register_global_property(js_string!("__galeConfig"), input, Attribute::empty())
        .map_err(js_message)?;
    context
        .register_global_property(
            js_string!("__galeProfileName"),
            js_string!(name),
            Attribute::empty(),
        )
        .map_err(js_message)?;

    let deadline = Instant::now() + Duration::from_millis(500);
    let mut steps = 4096;
    evaluate(source, context, deadline, &mut steps)?;
    let output = evaluate(INVOKE, context, deadline, &mut steps)?
        .as_string()
        .filter(|s| s.len() <= MAX_RESULT_BYTES)
        .ok_or_else(|| "JavaScript did not return a bounded configuration object".to_owned())?;
    let output = output.to_std_string_escaped();
    let result: Value = serde_json::from_str(&output)
        .map_err(|_| "JavaScript result is not a valid configuration object".to_owned())?;
    if !result.is_object() {
        return Err("JavaScript must return a configuration object".into());
    }
    Ok(result)
}

fn evaluate(
    source: &str,
    context: &mut Context,
    deadline: Instant,
    steps: &mut usize,
) -> Result<JsValue, String> {
    let script = Script::parse(Source::from_bytes(source), None, context).map_err(js_message)?;
    let mut task = std::pin::pin!(script.evaluate_async_with_budget(context, 1024));
    let mut poll = PollContext::from_waker(Waker::noop());
    loop {
        if *steps == 0 || Instant::now() >= deadline {
            return Err("JavaScript exceeded the execution budget".into());
        }
        *steps -= 1;
        match task.as_mut().poll(&mut poll) {
            Poll::Ready(result) => return result.map_err(js_message),
            Poll::Pending => {}
        }
    }
}

fn js_message(error: boa_engine::JsError) -> String {
    if matches!(error.as_engine(), Some(EngineError::RuntimeLimit(_))) {
        return "JavaScript exceeded the execution budget".into();
    }
    format!("JavaScript: {error}").chars().take(800).collect()
}

fn console_line(
    level: DiagnosticLevel,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    if let Some(log) = context.get_data::<Console>() {
        let mut log = log.borrow_mut();
        if log.len() < MAX_CONSOLE_LINES {
            let line = args
                .iter()
                .take(12)
                .map(|value| {
                    value
                        .as_string()
                        .map(|s| {
                            if s.len() > 4096 {
                                "[large string]".into()
                            } else {
                                s.to_std_string_escaped()
                            }
                        })
                        .or_else(|| value.as_number().map(|n| n.to_string()))
                        .or_else(|| value.as_boolean().map(|b| b.to_string()))
                        .unwrap_or_else(|| {
                            if value.is_object() {
                                "[object]".into()
                            } else if value.is_null() {
                                "null".into()
                            } else {
                                "undefined".into()
                            }
                        })
                })
                .collect::<Vec<_>>()
                .join(" ");
            log.push((level, line.chars().take(400).collect()));
        }
    }
    Ok(JsValue::undefined())
}
