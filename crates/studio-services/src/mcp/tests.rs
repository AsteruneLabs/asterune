use super::*;

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}
fn initialize() -> Value {
    request(
        1,
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}),
    )
}
#[test]
fn stdio_lifecycle() {
    let messages = [
        request(0, "tools/list", json!({})),
        initialize(),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        request(2, "tools/list", json!({})),
        request(
            3,
            "resources/read",
            json!({"uri":"asterune://studio/guide"}),
        ),
        json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"undo"}}),
        request(4, "tools/call", json!({"name":"get_scene","arguments":{}})),
        request(
            5,
            "tools/call",
            json!({"name":"get_instance","arguments":{"id":-1}}),
        ),
        request(
            6,
            "tools/call",
            json!({"name":"get_scene","arguments":{"surprise":true}}),
        ),
        request(7, "tools/call", json!({"name":"save_project"})),
        request(8, "missing", json!({})),
    ];
    let input = messages
        .iter()
        .map(|v| format!("{v}\n"))
        .collect::<String>()
        + "bad json\n";
    let mut output = Vec::new();
    let mut calls = Vec::new();
    let mut clients = Vec::new();
    serve_stdio(input.as_bytes(), &mut output, |name, _, client| {
        calls.push(name.to_owned());
        clients.push(client.map(str::to_owned));
        if name == "save_project" {
            Err("disk full".into())
        } else {
            Ok(text_result(json!({"project":"test"})))
        }
    })
    .unwrap();
    let responses: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        calls,
        [
            "project_language",
            "project_language",
            "get_scene",
            "save_project"
        ]
    );
    let named = |name: &str| Some(name.to_owned());
    assert_eq!(clients, [None, None, named("test"), named("test")]);
    assert_eq!(responses.len(), 10);
    assert_eq!(responses[0]["error"]["code"], -32000);
    assert_eq!(responses[1]["result"]["protocolVersion"], VERSION);
    let tools = responses[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 47);
    for name in [
        "texture_graph",
        "open_beside",
        "close_beside",
        "delete_scene",
    ] {
        assert!(tools.iter().any(|tool| tool["name"] == name), "{name}");
    }
    assert!(
        responses[3]["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Transform.Angles")
    );
    assert_eq!(responses[5]["error"]["code"], -32602);
    assert_eq!(responses[6]["error"]["code"], -32602);
    assert_eq!(responses[7]["result"]["isError"], true);
    assert_eq!(responses[8]["error"]["code"], -32601);
    assert_eq!(responses[9]["error"]["code"], -32700);
}
#[test]
fn guide_uses_project_language() {
    let astra = guide(Some("astra"));
    let rust = guide(Some("rust"));
    let both = guide(None);
    assert!(
        astra.contains("Create\nScript or ModuleScript instances"),
        "{astra}"
    );
    assert!(!astra.contains("write_code"));
    assert!(rust.contains("not Script instances") && rust.contains("write_code"));
    assert!(!rust.contains("Create\nScript or ModuleScript instances"));
    assert!(both.contains("write_code") && both.contains("ModuleScript instances"));
    assert!(!both.contains("{{gameplay}}"));
}
#[test]
fn schema_rejects_invalid_operations() {
    for value in [
        json!([]),
        json!({"label":"x","operations":[]}),
        json!({"label":"x","operations":[{"op":"create","class":"Part","typo":true}]}),
        json!({"label":"x","operations":[{"op":"set","id":0,"properties":{}}]}),
    ] {
        assert!(validate("edit_scene", &value).is_err(), "{value}");
    }
    assert!(validate("edit_scene",&json!({"label":"x","operations":[{"op":"create","class":"Part","key":"wall"},{"op":"set","id":"wall","properties":{"Size":[3,4,5]}}]})).is_ok());
    assert!(validate("render_scene", &json!({"width":100000})).is_err());
    assert!(validate("select_instances", &json!({"ids":[1,1]})).is_err());
    assert!(validate("get_scene", &json!({"offset":-1})).is_err());
}
#[test]
fn rejects_oversized_stdio_input() {
    assert!(
        serve_stdio(
            vec![b'x'; MAX_MESSAGE + 1].as_slice(),
            Vec::new(),
            |_, _, _| unreachable!()
        )
        .is_err()
    );
}
