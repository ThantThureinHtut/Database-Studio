//! Local stdio only. The host can draft a proposal, never approve one.
use super::{Engine, parse, rules};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

fn tools() -> Value {
    let definitions = json!({"tools":[
        {"name":"get_rules","description":"Get DataStudio's plan format and approval rules.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
        {"name":"preview_plan","description":"Validate one DataStudio proposal. Return the SQL preview and a JSON ticket the user can import in SQL Assistant. No database access.","inputSchema":{"type":"object","properties":{"dialect":{"type":"string","enum":["sqlite","postgres","mysql","sqlserver","mongodb","redis"]},"plan":{"type":"object"}},"required":["dialect","plan"],"additionalProperties":false}}
    ]});
    #[cfg(unix)]
    {
        let mut definitions = definitions;
        let mut submit = definitions["tools"][1].clone();
        submit["name"] = json!("request_review");
        submit["description"] = json!(
            "Send one proposal to the user's open SQL Assistant. Requires the one-time code the user gets from Receive. No execution or read access."
        );
        submit["inputSchema"]["properties"]["code"] =
            json!({"type":"string","pattern":"^[0-9a-f]{32}$"});
        submit["inputSchema"]["required"] = json!(["dialect", "plan", "code"]);
        definitions["tools"].as_array_mut().unwrap().push(submit);
        definitions
    }
    #[cfg(not(unix))]
    definitions
}

fn preview(args: &Value, submit: bool) -> Result<String, &'static str> {
    let engine = match args["dialect"].as_str() {
        Some("sqlite") => Engine::Sqlite,
        Some("postgres") => Engine::Postgres,
        Some("mysql") => Engine::Mysql,
        Some("sqlserver") => Engine::SqlServer,
        Some("mongodb") => Engine::Mongo,
        Some("redis") => Engine::Redis,
        _ => return Err("Unknown dialect"),
    };
    if args.as_object().map(|a| a.len()) != Some(if submit { 3 } else { 2 }) {
        return Err("Unexpected arguments");
    }
    let ticket = args["plan"].to_string();
    let sql = parse(engine, &ticket)?.preview(engine);
    #[cfg(unix)]
    if submit {
        return super::inbox::send(
            args["code"].as_str().ok_or("Missing code")?,
            engine,
            &ticket,
        );
    }
    Ok(format!(
        "Draft only. Open SQL Assistant and import the JSON for local review.\n{sql}\n{ticket}"
    ))
}

fn respond(request: Value, ready: &mut bool) -> Option<Value> {
    let id = request.get("id")?;
    let params = &request["params"];
    let error = |code: i32, message: &str| json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}});
    if request["jsonrpc"] != "2.0" || !(id.is_string() || id.is_number()) {
        return Some(error(-32600, "Invalid request"));
    }
    let result = match request["method"].as_str()? {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            *ready = true;
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"datastudio","version":env!("CARGO_PKG_VERSION")},"instructions":"Call get_rules first. Only draft plans. The user enters values and approves in DataStudio."})
        }
        "ping" => json!({}),
        "tools/list" if *ready => tools(),
        "tools/call" if *ready => {
            let response = match params["name"].as_str() {
                Some("get_rules") => Ok(rules(None)),
                Some("preview_plan") => preview(&params["arguments"], false),
                #[cfg(unix)]
                Some("request_review") => preview(&params["arguments"], true),
                _ => return Some(error(-32602, "Unknown tool")),
            };
            json!({"isError":response.is_err(),"content":[{"type":"text","text":response.unwrap_or_else(str::to_owned)}]})
        }
        _ => return Some(error(-32601, "Method unavailable")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub(crate) fn serve() {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut ready = false;
    loop {
        let mut line = Vec::new();
        if !matches!(
            input.by_ref().take(65537).read_until(b'\n', &mut line),
            Ok(1..=65536)
        ) {
            break;
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(request) => respond(request, &mut ready),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}}),
            ),
        };
        if let Some(reply) = reply
            && (writeln!(output, "{reply}").is_err() || output.flush().is_err())
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_proposal_tools_are_available() {
        let mut ready = false;
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}});
        assert_eq!(
            respond(init, &mut ready).unwrap()["result"]["protocolVersion"],
            "2025-06-18"
        );
        let mut call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"preview_plan","arguments":{"dialect":"sqlite","plan":{"op":"update","table":"staff","columns":["city"]}}}});
        assert!(
            respond(call.clone(), &mut ready).unwrap()["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("WHERE")
        );
        call["params"]["name"] = json!("execute_sql");
        assert_eq!(respond(call, &mut ready).unwrap()["error"]["code"], -32602);
    }
    #[cfg(unix)]
    #[test]
    fn one_time_review_handoff() {
        use crate::desktop::assistant::inbox;
        let key = inbox::code().unwrap();
        let runtime = crate::desktop::live_catalog::runtime().unwrap();
        let receive = runtime.spawn(inbox::receive(key.clone(), Engine::Sqlite));
        let args = json!({"code":key,"dialect":"sqlite","plan":{"op":"delete","table":"staff"}});
        for _ in 0..100 {
            if preview(&args, true).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        runtime.block_on(async {
            assert!(matches!(
                tokio::time::timeout(std::time::Duration::from_secs(2), receive)
                    .await
                    .unwrap()
                    .unwrap(),
                Ok(super::super::Plan::Change(_))
            ))
        });
        assert!(preview(&args, true).is_err());
    }
}
