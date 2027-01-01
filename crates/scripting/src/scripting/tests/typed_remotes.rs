use asterune_game_protocol::{RemoteValue, SharedString};

use crate::instance::ClassId;
use crate::scripting::tests::{host, run_checked};

fn text(value: &str) -> RemoteValue {
    RemoteValue::String(SharedString {
        id: 0,
        value: Some(value.to_owned()),
    })
}

#[test]
fn buffers_cross_remotes_and_shared_tables() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        _G.remote = Instance.new("RemoteEvent", game:GetService("Shared"))
        _G.remote.OnServerEvent:Connect(function(player, data)
            _G.got = data
        end)
        local data = buffer.create(4)
        buffer.writeu32(data, 0, 0xDEADBEEF)
        _G.remote:FireAllClients(data)
        local shared = SharedTable.new({ bytes = data })
        assert(typeof(shared.bytes) == "buffer" and buffer.readu32(shared.bytes, 0) == 0xDEADBEEF)
        assert(not pcall(function() _G.remote:FireAllClients(buffer.create(64 * 1024 + 1)) end),
            "a buffer past the limit is refused at the call")
        "#,
        "buffers",
    );
    let messages = host.drain_remote_messages();
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0].arguments,
        vec![RemoteValue::Buffer(0xDEADBEEFu32.to_le_bytes().to_vec())]
    );
    let remote = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .find_first_child_of_class(storage, ClassId::RemoteEvent, false)
            .unwrap()
    };
    host.fire_remote_event(remote, 7, &[RemoteValue::Buffer(vec![1, 2, 3])])
        .unwrap();
    run_checked(
        &host,
        r#"assert(typeof(_G.got) == "buffer" and buffer.len(_G.got) == 3 and buffer.readu8(_G.got, 2) == 3)"#,
        "received",
    );
}

#[test]
fn typed_remote_validates_payload_at_both_ends() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local remote = Instance.new("RemoteEvent", game:GetService("Shared"))
        _G.remote = remote
        remote:SetArgumentTypes({ "integer(1, 5)", "{ name: string(8), tags: { string }? }", "buffer(4)?" })
        local types = remote:GetArgumentTypes()
        assert(#types == 3 and types[1] == "integer(1, 5)")
        assert(not pcall(function() remote:SetArgumentTypes({ "integer(5, 1)" }) end))
        assert(not pcall(function() remote:SetArgumentTypes({ "Banana" }) end))

        remote:FireAllClients(3, { name = "ok", tags = { "a" } })
        local ok, why = pcall(function() remote:FireAllClients(9, { name = "ok" }) end)
        assert(not ok and string.find(tostring(why), "argument 1"), tostring(why))
        ok, why = pcall(function() remote:FireAllClients(1, { name = "way too long a name" }) end)
        assert(not ok and string.find(tostring(why), "name"), tostring(why))
        ok, why = pcall(function() remote:FireAllClients(1, { name = "x", extra = true }) end)
        assert(not ok and string.find(tostring(why), "extra"), tostring(why))
        ok = pcall(function() remote:FireAllClients(1, { name = "x" }, buffer.create(5)) end)
        assert(not ok)

        _G.heard, _G.rejected = 0, {}
        remote.OnServerEvent:Connect(function() _G.heard += 1 end)
        remote.Rejected:Connect(function(player, reason)
            table.insert(_G.rejected, reason)
        end)
        "#,
        "typed",
    );
    assert_eq!(
        host.drain_remote_messages().len(),
        1,
        "only the call that fit was sent"
    );
    let remote = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .find_first_child_of_class(storage, ClassId::RemoteEvent, false)
            .unwrap()
    };
    let good = RemoteValue::Map(vec![(text("name"), text("ok"))]);
    host.fire_remote_event(remote, 7, &[RemoteValue::Number(2.0), good.clone()])
        .unwrap();
    host.fire_remote_event(
        remote,
        7,
        &[RemoteValue::Number(2.0), RemoteValue::Number(1.0)],
    )
    .unwrap();
    host.fire_remote_event(remote, 7, &[text("2"), good])
        .unwrap();
    run_checked(
        &host,
        r#"
        assert(_G.heard == 1, tostring(_G.heard))
        assert(#_G.rejected == 2, #_G.rejected)
        assert(string.find(_G.rejected[1], "expected a table"), _G.rejected[1])
        _G.remote:SetArgumentTypes(nil)
        assert(_G.remote:GetArgumentTypes() == nil)
        "#,
        "rejected",
    );
}

#[test]
fn invalid_typed_invocation_returns_error() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local remote = Instance.new("RemoteFunction", game:GetService("Shared"))
        remote:SetArgumentTypes({ "Vector3", "Object?" })
        remote.OnServerInvoke = function(player, at) return at.X end
        "#,
        "function",
    );
    let remote = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .find_first_child_of_class(storage, ClassId::RemoteFunction, false)
            .unwrap()
    };
    let call = host.begin_remote_invocation(remote, Some(7), &[text("not a vector")]);
    let result = host
        .drain_remote_invocation_results()
        .into_iter()
        .find(|finished| finished.call_id == call)
        .expect("refused at once");
    assert!(result.result.is_err());
    let world_root = world.borrow().world_root_id();
    let call = host.begin_remote_invocation(
        remote,
        Some(7),
        &[
            RemoteValue::Vector3(asterune_game_protocol::Vec3([1.0, 2.0, 3.0])),
            RemoteValue::Instance(world_root),
        ],
    );
    let result = host
        .drain_remote_invocation_results()
        .into_iter()
        .find(|finished| finished.call_id == call)
        .expect("refused at once");
    let error = result.result.unwrap_err();
    assert!(error.contains("do not fit"), "{error}");
}
