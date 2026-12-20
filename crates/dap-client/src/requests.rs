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

/// hexdbg's `showRegisters` (its `CONFIGURATION.md`) added to a `launch` or `attach`'s
/// arguments: each frame's `scopes` gain a `Registers` scope after `Locals`
/// (`presentationHint: "registers"`); a caller frame's is `Registers (partial)`, marked
/// `hexdbgPartial: true`. Off unless asked, so a client that does not send it sees the
/// scopes it always saw.
pub fn show_registers(mut arguments: Value) -> Value {
    arguments["showRegisters"] = json!(true);
    arguments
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

/// `configurationDone` takes no arguments.
pub fn configuration_done() -> Value {
    json!({})
}

// ---- reading response bodies ----

/// A memory reference or instruction address as a number. hexdbg writes them `0x...`, and
/// not always at one width (a frame's `instructionPointerReference` is `0x10b0c1e88` where
/// `disassemble` gives the same instruction as `0x000000010b0c1e88`), so compare these, not
/// the strings.
pub fn parse_address(s: &str) -> Option<u64> {
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    u64::from_str_radix(hex, 16).ok()
}

/// A `readMemory` body: the bytes read from `address`, then `unreadable` bytes past them
/// that could not be read (DAP's `unreadableBytes`). A hex view shows those as `??`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memory {
    pub address: u64,
    pub data: Vec<u8>,
    pub unreadable: u64,
}

/// `None` when the body has no parseable `address` or its `data` is not base64.
pub fn memory(body: &Value) -> Option<Memory> {
    let address = parse_address(body["address"].as_str()?)?;
    let data = match body["data"].as_str() {
        Some(d) => base64_decode(d)?,
        None => Vec::new(),
    };
    Some(Memory { address, data, unreadable: body["unreadableBytes"].as_u64().unwrap_or(0) })
}

/// Standard base64 (RFC 4648, `+/`, `=` padding optional), as DAP's `readMemory` sends.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Standard base64 with padding, for `writeMemory`.
pub fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for n in 0..40usize {
            let bytes: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(base64_decode(&base64_encode(&bytes)).unwrap(), bytes, "length {n}");
        }
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_decode("Zm8").unwrap(), b"fo");
        assert_eq!(base64_decode("AwAAAA==").unwrap(), [3, 0, 0, 0]);
        assert!(base64_decode("not base64!").is_none());
    }

    #[test]
    fn addresses_compare_as_numbers() {
        assert_eq!(parse_address("0x10b0c1e88"), parse_address("0x000000010b0c1e88"));
        assert_eq!(parse_address("0x0"), Some(0));
        assert_eq!(parse_address("1234"), None);
        assert_eq!(parse_address("0xzz"), None);
    }

    #[test]
    fn show_registers_adds_the_attribute_and_keeps_the_rest() {
        let v = show_registers(launch("/p/App.dll", &[], None, false));
        assert_eq!(v["showRegisters"], true);
        assert_eq!(v["program"], "/p/App.dll");
        assert_eq!(show_registers(attach(42))["processId"], 42);
    }

    #[test]
    fn memory_bodies() {
        let m = memory(&json!({ "address": "0x16d04d4f4", "data": "AwAAAA==" })).unwrap();
        assert_eq!(m, Memory { address: 0x16d04d4f4, data: vec![3, 0, 0, 0], unreadable: 0 });
        let none = memory(&json!({ "address": "0x0", "unreadableBytes": 16 })).unwrap();
        assert_eq!((none.data.len(), none.unreadable), (0, 16));
        assert!(memory(&json!({ "data": "AA==" })).is_none());
    }
}
