//! Argument builders for the requests hdbgui sends, so the UI does not spell DAP JSON by
//! hand. Each returns the `arguments` object for [`crate::Client::request`]; the command
//! name is the function's DAP name. Response bodies stay `serde_json::Value` for now:
//! hdbgui reads the fields it shows.
//!
//! Spelled from the DAP specification and hexdbg's `CONFIGURATION.md`
//! (`../hexdbg/hexdbg/CONFIGURATION.md`).

use serde_json::{json, Value};

/// `initialize`: hdbgui's client capabilities. Claims memory references, variable types,
/// the `invalidated` event, and paging; does NOT claim `runInTerminal` or `startDebugging`.
pub fn initialize() -> Value {
    json!({
        "clientID": "hdbgui",
        "clientName": "hexdbg-ui",
        "adapterID": "coreclr",
        "linesStartAt1": true,
        "columnsStartAt1": true,
        "pathFormat": "path",
        "supportsVariableType": true,
        "supportsVariablePaging": true,
        "supportsMemoryReferences": true,
        "supportsInvalidatedEvent": true,
        "supportsRunInTerminalRequest": false,
        "supportsStartDebuggingRequest": false,
    })
}

/// `launch` of a built .NET program (its `.dll`), `stopAtEntry` as asked.
pub fn launch(program: &str, args: &[String], cwd: Option<&str>, stop_at_entry: bool) -> Value {
    let mut v = json!({
        "program": program,
        "args": args,
        "stopAtEntry": stop_at_entry,
        "console": "internalConsole",
    });
    if let Some(cwd) = cwd {
        v["cwd"] = json!(cwd);
    }
    v
}

/// `attach` to a running process by pid.
pub fn attach(pid: u32) -> Value {
    json!({ "processId": pid })
}

/// `setBreakpoints`: the whole list for one file (DAP replaces, it does not add).
pub fn set_breakpoints(path: &str, lines: &[u32]) -> Value {
    let bps: Vec<Value> = lines.iter().map(|l| json!({ "line": l })).collect();
    json!({ "source": { "path": path }, "breakpoints": bps })
}

pub fn stack_trace(thread_id: i64, start: i64, levels: i64) -> Value {
    json!({ "threadId": thread_id, "startFrame": start, "levels": levels })
}

pub fn scopes(frame_id: i64) -> Value {
    json!({ "frameId": frame_id })
}

pub fn variables(reference: i64) -> Value {
    json!({ "variablesReference": reference })
}

/// `evaluate`; `context` is `watch`, `repl` or `hover`.
pub fn evaluate(expression: &str, frame_id: Option<i64>, context: &str) -> Value {
    let mut v = json!({ "expression": expression, "context": context });
    if let Some(f) = frame_id {
        v["frameId"] = json!(f);
    }
    v
}

/// `readMemory`: `memory_reference` as a value or frame handed it out, or an address
/// written `0x...`.
pub fn read_memory(memory_reference: &str, offset: i64, count: u64) -> Value {
    json!({ "memoryReference": memory_reference, "offset": offset, "count": count })
}

pub fn disassemble(memory_reference: &str, instruction_offset: i64, instruction_count: i64) -> Value {
    json!({
        "memoryReference": memory_reference,
        "instructionOffset": instruction_offset,
        "instructionCount": instruction_count,
        "resolveSymbols": true,
    })
}

/// `continue`, `next`, `stepIn`, `stepOut`, `pause`: all take just the thread.
pub fn thread(thread_id: i64) -> Value {
    json!({ "threadId": thread_id })
}

pub fn disconnect(terminate: bool) -> Value {
    json!({ "terminateDebuggee": terminate })
}
