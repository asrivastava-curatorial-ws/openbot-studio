//! JavaScript in code steps and API definitions, in an engine of its own that can reach nothing but
//! the values it is given: no files, no network, limited memory and time.

use rquickjs::{CatchResultExt, Context, Ctx, Function, Runtime};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const MEMORY: usize = 64 << 20;
const STACK: usize = 512 << 10;
const MAX_RESULT: usize = 2 << 20;

fn sandbox<T>(limit: Duration, work: impl FnOnce(&Ctx) -> Result<T, String>) -> Result<T, String> {
    let fail = |e: rquickjs::Error| e.to_string();
    let runtime = Runtime::new().map_err(fail)?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    let until = Instant::now() + limit;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > until)));
    let context = Context::full(&runtime).map_err(fail)?;
    context.with(|ctx| work(&ctx)).map_err(|e| if Instant::now() > until { format!("it took longer than {} s", limit.as_secs()) } else { e })
}

/// The mistake in words, with its line in the author's own code.
fn explain(e: rquickjs::CaughtError, lines_before: i64) -> String {
    match e {
        rquickjs::CaughtError::Exception(x) => {
            let message = x.message().unwrap_or_default();
            let line = x.stack().and_then(|s| {
                let at = s.find("step.js:")? + 8;
                s[at..].chars().take_while(char::is_ascii_digit).collect::<String>().parse::<i64>().ok()
            });
            match line.map(|l| l - lines_before).filter(|l| *l > 0) {
                Some(l) => format!("line {l}: {message}"),
                None => message,
            }
        }
        rquickjs::CaughtError::Value(v) => v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| "it threw a value that isn't an error".into()),
        rquickjs::CaughtError::Error(e) => e.to_string(),
    }
}

/// Makes a function of a script, which gets `use strict` to begin with. Code from elsewhere that only that forbids
/// runs without it.
fn compile<'js>(ctx: &Ctx<'js>, script: impl Fn(&str) -> String) -> Result<Function<'js>, String> {
    let go = |strict: bool| {
        let mut o = rquickjs::context::EvalOptions::default();
        (o.filename, o.strict) = (Some("step.js".into()), strict);
        ctx.eval_with_options(script(if strict { "'use strict';" } else { "" }), o).catch(ctx).map_err(|e| explain(e, 1))
    };
    go(true).or_else(|e| if e.contains("strict mode") { go(false) } else { Err(e) })
}

/// Runs a code step. Returns what `vars` holds afterwards, what the code returned, and what it logged.
pub fn run(code: &str, input: &Value, limit: Duration) -> Result<(Value, Vec<String>), String> {
    // The author's code starts on the second line.
    let script = |strict: &str| {
        format!(
        "(function (__input, __log) {{ {strict} const {{ vars, last, lang, secret }} = JSON.parse(__input); const __say = (...a) => __log(a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' ')); const console = {{ log: __say, info: __say, warn: __say, error: __say, debug: __say }}; const __result = (function () {{\n{code}\n}})(); return JSON.stringify({{ vars, result: __result }}); }})"
    )
    };
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let out = sandbox(limit, |ctx| {
        let f = compile(ctx, script)?;
        let lines = log.clone();
        let say = Function::new(ctx.clone(), move |text: String| {
            let mut lines = lines.borrow_mut();
            if lines.len() < 50 {
                lines.push(openbot_core::engine::clip(&text, 500));
            }
        })
        .map_err(|e| e.to_string())?;
        f.call::<_, String>((input.to_string(), say)).catch(ctx).map_err(|e| explain(e, 1))
    })?;
    if out.len() > MAX_RESULT {
        return Err("the result is too large".into());
    }
    let mut value: Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    if value["result"].is_null() {
        value["result"] = Value::Null;
    }
    let lines = log.borrow().clone();
    Ok((value, lines))
}

/// Works out one expression for an API definition: `js: Object.entries(body.rooms).flat()`.
pub fn eval(expr: &str, names: &[(&str, &Value)]) -> Result<Value, String> {
    let list = names.iter().map(|n| n.0).collect::<Vec<_>>().join(", ");
    let script = format!("(function (__input) {{ 'use strict'; const {{ {list} }} = JSON.parse(__input); const __r = (\n{expr}\n); return JSON.stringify(__r === undefined ? null : __r); }})");
    let input: serde_json::Map<String, Value> = names.iter().map(|(k, v)| (k.to_string(), (*v).clone())).collect();
    let out = sandbox(Duration::from_secs(2), |ctx| {
        let f: Function = ctx.eval(script).catch(ctx).map_err(|e| explain(e, 1))?;
        f.call::<_, String>((json!(input).to_string(),)).catch(ctx).map_err(|e| explain(e, 1))
    })?;
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

/// Finds typing mistakes without running anything.
pub fn check(code: &str) -> Result<(), String> {
    sandbox(Duration::from_secs(2), |ctx| compile(ctx, |strict| format!("(function (vars, last, lang, secret, console) {{ {strict}\n{code}\n}})")).map(|_| ()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(code: &str) -> Result<(Value, Vec<String>), String> {
        run(code, &json!({ "vars": { "n": 2, "list": [3, 1, 2] }, "last": "ಹಾಯ್", "lang": "kn", "secret": { "key": "k" } }), Duration::from_secs(1))
    }

    #[test]
    fn runs_code() {
        let (v, log) = go("vars.n += 1; vars.list.sort(); console.log('hi', vars.list); return { said: last, d: new Date(0).toISOString() }").unwrap();
        assert_eq!(v, json!({ "vars": { "n": 3, "list": [1, 2, 3] }, "result": { "said": "ಹಾಯ್", "d": "1970-01-01T00:00:00.000Z" } }));
        assert_eq!(log, ["hi [1,2,3]"]);
        assert_eq!(go("vars.n = 5").unwrap().0, json!({ "vars": { "n": 5, "list": [3, 1, 2] }, "result": null }));
    }

    #[test]
    fn mistakes_name_their_line() {
        assert_eq!(go("let a = 1;\na.b.c();").unwrap_err(), "line 2: cannot read property 'c' of undefined");
        assert!(go("let a = ;").unwrap_err().starts_with("line 1:"), "{}", go("let a = ;").unwrap_err());
        assert_eq!(go("throw new Error('no seats')").unwrap_err(), "line 1: no seats");
        assert!(check("return vars.n + 1").is_ok());
        assert!(check("return (").is_err());
        // As in code that was written for somewhere less strict.
        assert_eq!(go("let phone = 0102;\nreturn phone").unwrap().0["result"], 66);
        assert!(check("return 010").is_ok());
        assert!(go("total = 1").unwrap_err().contains("total"));
    }

    #[test]
    fn it_can_not_get_out() {
        assert!(go("while (true) {}").unwrap_err().contains("longer than 1 s"));
        assert!(go("let a = []; while (true) a.push(new Array(1e5).fill(1))").is_err());
        assert!(go("function f() { f(); } f();").is_err());
        for name in ["require", "process", "fetch", "std", "os", "Deno", "setTimeout"] {
            assert_eq!(go(&format!("return typeof {name}")).unwrap().0["result"], "undefined");
        }
    }

    #[test]
    fn expressions() {
        let body = json!({ "rooms": { "!a": { "events": [1, 2] }, "!b": { "events": [3] } } });
        let got = eval("Object.entries(body.rooms).flatMap(([id, r]) => r.events.map(n => ({ id, n })))", &[("body", &body)]).unwrap();
        assert_eq!(got, json!([{ "id": "!a", "n": 1 }, { "id": "!a", "n": 2 }, { "id": "!b", "n": 3 }]));
        assert_eq!(eval("body.nothing", &[("body", &body)]).unwrap(), Value::Null);
        assert!(eval("body.nothing.more", &[("body", &body)]).is_err());
    }
}
