//! An MCP client over the standard input and output of `bicraft-cli mcp`, as an agent has.
//!
//! Role: connect command (mcp)

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{Value, json};

/// The longest a call may take before the server is taken for stuck.
const PATIENCE: Duration = Duration::from_secs(120);

pub struct Client {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    id: u64,
}

impl Client {
    /// Starts `command` (`bicraft-cli mcp`, its folder and variables set) and greets it.
    pub fn start(mut command: Command) -> Result<Client, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("bicraft-cli mcp: {e}"))?;
        let stdin = child.stdin.take().ok_or("bicraft-cli mcp: no stdin")?;
        let stdout = child.stdout.take().ok_or("bicraft-cli mcp: no stdout")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let mut c = Client {
            child,
            stdin,
            lines,
            id: 0,
        };
        c.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "doc-commands", "version": "0"}}),
        )?;
        c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(c)
    }

    fn send(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{v}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("bicraft-cli mcp: {e}"))
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.id += 1;
        let id = self.id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let line = self
                .lines
                .recv_timeout(PATIENCE)
                .map_err(|e| format!("bicraft-cli mcp: no answer to {method}: {e}"))?;
            let v: Value =
                serde_json::from_str(&line).map_err(|e| format!("bicraft-cli mcp: not JSON: {e}"))?;
            if v.get("id") == Some(&json!(id)) {
                return match v.get("error") {
                    Some(e) => Err(e.to_string()),
                    None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                };
            }
        }
    }

    /// Calls a tool: its structured content, or the message of its error.
    pub fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        let r = self.request("tools/call", json!({"name": name, "arguments": arguments}))?;
        let content = r.get("structuredContent").cloned().unwrap_or(Value::Null);
        if r.get("isError") == Some(&json!(true)) {
            return Err(content
                .get("error")
                .and_then(Value::as_str)
                .map_or_else(|| content.to_string(), str::to_owned));
        }
        Ok(content)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // our own child, by its handle
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
