use super::plugin::Bench;
use super::*;
use crate::plugins::{DocumentAccess, Origin, Permissions, store};

fn load(bench: &Bench, host: &StudioHost, id: &str, permissions: Permissions) {
    bench.plugin(
        id,
        &format!(
            r#"{{ "name": "{id}", "version": "1.0.0", "asterune": "*", "roles": ["editor"],
                "editor": {{ "name": "Access test", "permissions": {{ "document": "{}", "scripts": {} }} }} }}"#,
            permissions.document.name(),
            permissions.scripts,
        ),
        &[("editor/init.astra", "return function() end")],
    );
    let key = store::state_key(Origin::Project, id, Some(&bench.root));
    host.invoke("plugins.approve", &json!({ "key": key }))
        .unwrap();
    host.invoke("plugins.load", &json!({ "id": id })).unwrap();
}

fn call(host: &StudioHost, plugin: &str, method: &str, payload: Value) -> Result<Value, String> {
    host.invoke(
        "plugins.call",
        &json!({ "plugin": plugin, "method": method, "payload": payload }),
    )
    .map_err(|failure| failure.message)
}

#[test]
fn plugin_permissions_are_checked_before_payloads_or_effects() {
    let bench = Bench::new("access-boundary");
    let host = StudioHost::new(bench.project());
    load(&bench, &host, "@test/empty", Permissions::default());
    let chosen = bench.root.join("chosen.txt");
    std::fs::write(&chosen, "chosen by the user").unwrap();
    host.queue_plugin_pick(chosen);
    let before = host.project.borrow().document().to_astx().unwrap();
    let revision = host.project.borrow().document().revision();
    let history = host.project.borrow().document().history().len();

    for (methods, grant) in [
        (
            &[
                "document.root",
                "document.nodes",
                "document.children",
                "document.descendants",
                "document.relocate",
                "document.properties",
                "document.attributes",
                "document.find",
                "document.query",
                "document.session",
                "selection.get",
                "selection.set",
            ][..],
            r#""document": "read""#,
        ),
        (
            &[
                "document.edit",
                "document.begin",
                "document.preview",
                "document.commit",
                "document.cancel",
            ][..],
            r#""document": "write""#,
        ),
        (
            &["document.execute", "document.source"][..],
            r#""scripts": true"#,
        ),
        (
            &["files.pick", "files.poll", "files.save"][..],
            r#""files": true"#,
        ),
        (&["assets.list", "assets.read"][..], r#""assets": "read""#),
        (&["assets.import"][..], r#""assets": "write""#),
    ] {
        for method in methods {
            let error = call(&host, "@test/empty", method, Value::Null).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "Permission denied for Access test. Add {grant} to editor.permissions in package.json"
                ),
                "{method}",
            );
        }
    }
    let project = host.project.borrow();
    let document = project.document();
    assert_eq!(document.to_astx().unwrap(), before);
    assert_eq!(document.revision(), revision);
    assert_eq!(document.history().len(), history);
    assert!(document.preview().is_none());
    assert!(document.selection().next().is_none());
    drop(project);

    let picked = host.invoke("plugins.pickFile", &json!({})).unwrap();
    assert_eq!(picked["token"], 1);
    let file = host
        .invoke("plugins.pickPoll", &json!({ "token": picked["token"] }))
        .unwrap();
    assert_eq!(file["text"], "chosen by the user");

    call(
        &host,
        "@test/empty",
        "settings.set",
        json!({ "key": "theme", "value": "dark" }),
    )
    .unwrap();
    assert_eq!(
        call(&host, "@test/empty", "settings.get", json!({})).unwrap()["theme"],
        "dark"
    );
    call(
        &host,
        "@test/empty",
        "settings.replace",
        json!({ "data": { "count": 2 } }),
    )
    .unwrap();
    assert_eq!(
        call(&host, "@test/empty", "settings.get", json!({})).unwrap(),
        json!({ "count": 2 })
    );
    assert_eq!(
        call(
            &host,
            "@test/empty",
            "class.isA",
            json!({ "class": "Object", "ancestor": "Instance" })
        )
        .unwrap(),
        true
    );
    assert!(
        call(
            &host,
            "@test/empty",
            "class.superclass",
            json!({ "class": "Object" })
        )
        .unwrap()
        .is_string()
    );
    assert!(
        call(&host, "@test/empty", "document.revision", json!({})).unwrap()["revision"].is_string()
    );
    call(
        &host,
        "@test/empty",
        "output",
        json!({ "text": "plugin diagnostics" }),
    )
    .unwrap();
}

#[test]
fn plugin_source_edits_and_previews_require_script_permission() {
    let bench = Bench::new("source-boundary");
    let host = StudioHost::new(bench.project());
    load(
        &bench,
        &host,
        "@test/writer",
        Permissions {
            document: DocumentAccess::Write,
            ..Default::default()
        },
    );

    let operations = json!([
        { "op": "create", "class": "Object", "recipe": "Block", "name": "MustNotBeCreated" },
        { "op": "create", "class": "Script", "name": "Code", "properties": { "Source": "print('authored')" } },
    ]);
    let before = host.project.borrow().document().to_astx().unwrap();
    let history = host.project.borrow().document().history().len();
    assert!(
        call(
            &host,
            "@test/writer",
            "document.edit",
            json!({ "operations": operations })
        )
        .unwrap_err()
        .contains(r#""scripts": true"#)
    );
    assert_eq!(host.project.borrow().document().to_astx().unwrap(), before);
    assert_eq!(host.project.borrow().document().history().len(), history);

    let session = call(
        &host,
        "@test/writer",
        "document.begin",
        json!({ "label": "Preview" }),
    )
    .unwrap()["session"]
        .clone();
    assert!(
        call(
            &host,
            "@test/writer",
            "document.preview",
            json!({ "session": session, "operations": operations })
        )
        .unwrap_err()
        .contains(r#""scripts": true"#)
    );
    assert_eq!(host.project.borrow().document().to_astx().unwrap(), before);
    assert!(host.project.borrow().document().preview().is_some());
    call(
        &host,
        "@test/writer",
        "document.cancel",
        json!({ "session": session }),
    )
    .unwrap();
    assert_eq!(host.project.borrow().document().history().len(), history);

    load(
        &bench,
        &host,
        "@test/scripts",
        Permissions {
            document: DocumentAccess::Write,
            scripts: true,
            ..Default::default()
        },
    );
    call(
        &host,
        "@test/scripts",
        "document.edit",
        json!({ "operations": operations }),
    )
    .unwrap();
    assert_eq!(
        host.project.borrow().document().history().len(),
        history + 1
    );
    assert!(
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .any(|node| node.name == "Code")
    );
}

#[test]
fn plugin_view_permissions_exclude_document_and_manager_calls() {
    let bench = Bench::new("view-boundary");
    let host = StudioHost::new(bench.project());
    load(&bench, &host, "@test/empty", Permissions::default());
    load(
        &bench,
        &host,
        "@test/reader",
        Permissions {
            document: DocumentAccess::Read,
            ..Default::default()
        },
    );
    for method in [
        "viewport.raycast",
        "viewport.ray",
        "viewport.project",
        "viewport.camera",
        "viewport.lookAt",
    ] {
        for (plugin, read) in [("@test/empty", false), ("@test/reader", true)] {
            assert_eq!(
                host.invoke(
                    "plugins.allow",
                    &json!({ "plugin": plugin, "method": method })
                )
                .unwrap(),
                json!({ "read": read })
            );
            assert_eq!(
                call(&host, plugin, method, json!({})).unwrap_err(),
                format!("{method} is not a plugin method")
            );
        }
    }
    for method in [
        "plugins.list",
        "plugins.approve",
        "document.unknown",
        "viewport.unknown",
    ] {
        assert_eq!(
            call(&host, "@test/reader", method, json!({})).unwrap_err(),
            format!("{method} is not a plugin method")
        );
        assert_eq!(
            host.invoke(
                "plugins.allow",
                &json!({ "plugin": "@test/reader", "method": method })
            )
            .unwrap_err()
            .message,
            format!("{method} is not a plugin method")
        );
    }
    assert!(
        call(&host, "@test/reader", "document.root", json!({})).unwrap()["root"]["id"].is_number()
    );
    assert_eq!(
        call(&host, "@test/missing", "document.root", json!({})).unwrap_err(),
        "the plugin @test/missing is not running"
    );
}
