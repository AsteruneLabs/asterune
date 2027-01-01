use super::run_checked;
use crate::scripting::tests::{assert_no_script_errors, host, run_internal_checked};
use crate::serialize;

#[test]
fn dev_properties_describe_class() {
    let (_world, host) = host();
    run_internal_checked(
        &host,
        r#"
            local rows = AstDev.properties("Object")
            assert(#rows >= 8, "an Object has its frame and identity to edit, got " .. #rows)

            local byName = {}
            for _, row in rows do
                assert(byName[row.name] == nil, "no property is listed twice: " .. row.name)
                byName[row.name] = row
            end

            assert(byName.Position ~= nil, "Position is listed")
            assert(byName.Position.kind == "Vector3", "got " .. tostring(byName.Position.kind))
            assert(byName.Transform ~= nil and byName.LocalTransform ~= nil, "both frames are listed")
            assert(byName.Locked.kind == "boolean")
            assert(byName.Name.kind == "string")

            assert(byName.ClassName.owner == "Instance", tostring(byName.ClassName.owner))
            assert(byName.Position.owner == "Object", tostring(byName.Position.owner))
            assert(rows[1].owner == "Object", "the most derived class comes first")
            assert(byName.ClassName.readOnly == true, "and a read-only row says so")

            local frame = {}
            for _, row in AstDev.properties("Frame") do
                frame[row.name] = row
            end
            assert(frame.BackgroundColor ~= nil, "the live spelling is listed")
            assert(frame.BackgroundColor3 == nil, "and the old one is not")

            assert(#AstDev.properties("NotAClass") == 0)
        "#,
        "dev properties",
    );
}

#[test]
fn dev_properties_are_readable() {
    let (_world, host) = host();
    run_internal_checked(
        &host,
        r#"
            local object = Object.block()
            local rows = AstDev.properties("Object")
            local readable = 0
            for _, row in rows do
                if pcall(function() return (object :: any)[row.name] end) then
                    readable += 1
                end
            end
            assert(readable >= #rows * 0.7, `only {readable} of {#rows} properties read`)

            for _, name in { "Name", "Position", "Transform", "LocalTransform", "Rotation",
                             "Locked", "ClassName", "Parent" } do
                assert(pcall(function() return (object :: any)[name] end), name .. " does not read")
            end
        "#,
        "dev property reads",
    );
}

#[test]
fn dev_class_info_reports_class() {
    let (_world, host) = host();
    run_internal_checked(
        &host,
        r#"
            local object = AstDev.classInfo("Object")
            assert(object.name == "Object")
            assert(object.superclass == "Instance", tostring(object.superclass))
            assert(object.service == false)
            assert(object.creatable == true)
            assert(object.chain[1] == "Object" and object.chain[#object.chain] == "Instance")

            local world = AstDev.classInfo("World")
            assert(world.service == true, "a service says so")

            assert(AstDev.classInfo("NotAClass") == nil)

            local creatable = AstDev.creatableClasses()
            assert(#creatable > 20, "the insert menu has something in it")
            local names = {}
            for _, name in creatable do
                names[name] = true
            end
            assert(names.Object and names.Folder, "and the obvious ones are in it")
            assert(names.World == nil, "a service is not insertable")
        "#,
        "dev class info",
    );
}

#[test]
fn dev_api_denied_to_place_scripts() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local calls = {
                properties = function() return AstDev.properties("Part") end,
                classInfo = function() return AstDev.classInfo("Part") end,
                creatableClasses = function() return AstDev.creatableClasses() end,
                saveDirectory = function() return AstDev.saveDirectory() end,
                saveInstance = function() return AstDev.saveInstance(world, "no.astx") end,
            }
            for member, call in calls do
                local ok, err = pcall(call)
                assert(not ok, member .. " answered a place script")
                assert(string.find(tostring(err), "place script") ~= nil, tostring(err))
            end
        "#,
        "dev gate",
    );
    assert_no_script_errors(&host, "dev gate");
}

#[test]
fn save_instance_writes_loadable_file() {
    let directory = asterune_testkit::scratch_path("dev-explorer");
    let _ = std::fs::remove_dir_all(&directory);
    let (_world, host) = host();
    let path = directory.join("Crate.astx");
    run_internal_checked(
        &host,
        &format!(
            r#"
                local model = Instance.new("Object")
                model.Name = "Crate"
                local lid = Object.block()
                lid.Name = "Lid"
                lid:GetComponent(Geometry).Size = Vector3.new(3, 1, 5)
                lid.Parent = model
                model.Parent = world

                local written, bytes = AstDev.saveInstance(model, {path:?})
                assert(written == {path:?}, written)
                assert(bytes > 0, "the file has something in it")
            "#
        ),
        "dev save",
    );

    let bytes = std::fs::read(&path).expect("the file is on disk");
    let loaded = serialize::load_astx(&bytes).expect("and it loads");
    let names: Vec<&str> = loaded.iter().map(|node| node.name.as_str()).collect();
    assert!(names.contains(&"Crate"), "{names:?}");
    assert!(names.contains(&"Lid"), "{names:?}");
    assert_eq!(
        loaded.iter().count(),
        2,
        "only the branch that was asked for"
    );
    let _ = std::fs::remove_dir_all(&directory);
}
