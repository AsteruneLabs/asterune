use serde::Deserialize;

#[derive(Deserialize)]
struct Example {
    markdown: String,
    html: String,
    example: u32,
    section: String,
}

fn astra_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for byte in s.bytes() {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(byte as char),
            _ => out.push_str(&format!("\\{byte:03}")),
        }
    }
    out.push('"');
    out
}

fn check(examples: &str, gfm: bool, name: &str) {
    let examples: Vec<Example> = serde_json::from_str(examples).expect("the examples parse");
    let mut source = String::from(
        "local Markdown = require(\"@studio-internal/ui/markdown/Markdown\")\nlocal cases = {\n",
    );
    for example in &examples {
        source.push_str(&format!(
            "\t{{ {}, {}, {}, {} }},\n",
            example.example,
            astra_string(&example.markdown),
            astra_string(&example.html),
            astra_string(&example.section)
        ));
    }
    source.push_str(&format!(
        r#"}}
local options = {{ gfm = {gfm} }}
local failures = {{}}
for _, case in cases do
	local ok, out = pcall(function()
		return Markdown.html(Markdown.parse(case[2], options), options)
	end)
	if not ok or out ~= case[3] then
		table.insert(failures, `example {{case[1]}} ({{case[4]}}):\n--- markdown\n{{case[2]}}--- expected\n{{case[3]}}--- got\n{{out}}`)
	end
end
if #failures > 0 then
	error(`{{#failures}} of {{#cases}} examples failed:\n\n` .. table.concat(failures, "\n\n", 1, math.min(#failures, 40)), 0)
end
print(`{name}: {{#cases}} cases passed`)
"#
    ));
    super::tasks::run_feature_spec(&source, name);
}

#[test]
fn markdown_follows_every_commonmark_example() {
    check(
        include_str!("markdown/commonmark-0.31.2.json"),
        false,
        "markdown_commonmark",
    );
}

#[test]
fn markdown_follows_every_gfm_extension_example() {
    check(
        include_str!("markdown/gfm-extensions.json"),
        true,
        "markdown_gfm",
    );
}

#[test]
fn markdown_tree_includes_components_footnotes_and_tasks() {
    super::tasks::run_feature_spec(include_str!("markdown_feature.astra"), "markdown_feature");
}

#[test]
fn markdown_render_height_matches_layout() {
    super::tasks::run_feature_spec(
        include_str!("markdown_view_feature.astra"),
        "markdown_view_feature",
    );
}
