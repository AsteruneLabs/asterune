use super::member::{GLOBALS, MemberSpec, ThreadSafety, event, method, property};

pub(super) static MEMBERS: &[MemberSpec] = &[
    event("Time", "PhysicsStep").added(),
    event("Time", "AfterPhysicsStep").added(),
    event("Player", "EmoteRequested").added(),
    event("Time", "BeforeSimulation").added(),
    event("Time", "Update").added(),
    method("Time", "BindRender").added(),
    property("Sound", "PlaybackSpeed").added(),
    property("Sound", "Asset").added(),
    property("Sound", "Duration").added(),
    property("Sound", "Playing").added(),
    property("Sound", "PlaybackPosition").added(),
    property("Sound", "RolloffMinDistance").added(),
    property("Sound", "RolloffMaxDistance").added(),
    event("Sound", "DidLoop").added(),
    property("Environment", "Style").added(),
    method("Http", "Request").added(),
    method("Files", "Path")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Files", "PickOpenAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Files", "PickSaveAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Files", "PickFolderAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Graphics", "GetAdapterInfo")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Graphics", "GetSettings")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Graphics", "SetSetting")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Network", "Join")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Network", "Host")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Window", "CaptureAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("OS", "GetClipboardAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("OS", "GetHardwareInfo")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("OS", "GetPower")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("OS", "OpenUrl")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("OS", "Quit")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("OS", "RunAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("OS", "SendNotification")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("OS", "SetClipboard")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Sockets", "BindUdp")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Sockets", "ConnectTcpAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("GamePlatform", "UnlockAchievement")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("GamePlatform", "IsAchievementUnlocked")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("GamePlatform", "ClearAchievement")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("GamePlatform", "SetPresence")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("GamePlatform", "OpenOverlay")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Reflection", "GetThreadSafety")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Instance", "GetExecutionGroup")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    property("ExecutionGroup", "ExecutionMode").added(),
    property("Script", "RunsOn").added(),
    property("Script", "StartsEarly").added(),
    method("ExecutionGroup", "Message")
        .added()
        .parallel(ThreadSafety::WriteParallel),
    method("ExecutionGroup", "OnMessage")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("ExecutionGroup", "OnMessageParallel")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("ExecutionGroup", "GetScripts")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("RigidBody", "GetVelocityAtPosition")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("RigidBody", "GetNetworkOwner")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("RigidBody", "GetNetworkOwnershipAuto")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("RigidBody", "ApplyImpulse")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("RigidBody", "ApplyImpulseAtPosition")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("RigidBody", "ApplyAngularImpulse")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("RigidBody", "SetNetworkOwner")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("RigidBody", "SetNetworkOwnershipAuto")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Seat", "Sit")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Geometry", "GetMesh")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Geometry", "SetMesh")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Geometry", "MakeEditable")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Instance", "GetPropertyChangedSignal").parallel(ThreadSafety::SerialOnly),
    method("Instance", "GetAttributeChangedSignal").parallel(ThreadSafety::SerialOnly),
    method("Instance", "WaitForChild").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "GetHeight")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "Sample")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "ReadHeights")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "WriteHeights")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "CopyRegion")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "PasteRegion")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "GetMaterialColor").parallel(ThreadSafety::ReadParallel),
    method("Terrain", "FillBlock").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "FillBall").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "FillCylinder").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "FillWedge").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "FillRegion").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "ReplaceMaterial").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "Clear").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "SetMaterialColor").parallel(ThreadSafety::SerialOnly),
    method("Terrain", "FillCapsule")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "Sculpt")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "Generate")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "SetMaterialVariant")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "SetMaterialRuggedness")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "SetLayer")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "RemoveLayer")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "GetLayers")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "SetMaterialRules")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "GetMaterialRules")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "GetMaterialRuggedness")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "GetMaterialVariant")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Terrain", "FillRegionAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "ClearRegionAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "ReplaceMaterialAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "GenerateAsync")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Terrain", "ImportHeightmap")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    property("Camera", "ProjectionType").added(),
    property("Camera", "OrthographicSize").added(),
    property("Camera", "NearClip").added(),
    property("Camera", "CullingMask").added(),
    method("Player", "PlayEmote").parallel(ThreadSafety::SerialOnly),
    method("Time", "BindRender").parallel(ThreadSafety::SerialOnly),
    method("DataModel", "GetService").parallel(ThreadSafety::ReadParallel),
    method("DataModel", "FindService").parallel(ThreadSafety::ReadParallel),
    method("DataModel", "BindToClose").parallel(ThreadSafety::SerialOnly),
    method("Scripts", "GetScriptStats").parallel(ThreadSafety::ReadParallel),
    method("Scripts", "GetRunningScriptCount").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "CanParent").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "ClassIsA").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "GetAcceptedChildren").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "GetClass").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "GetClasses").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "GetFamilies").parallel(ThreadSafety::ReadParallel),
    method("Reflection", "GetHome").parallel(ThreadSafety::ReadParallel),
    method("Selection", "Get").parallel(ThreadSafety::ReadParallel),
    method("Selection", "Set").parallel(ThreadSafety::SerialOnly),
    method("UI", "RegisterSetCore")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "SetCore")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "RegisterGetCore")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "GetCore")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Input", "GetAction")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Input", "AddContext")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Input", "RemoveContext")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Input", "GetActiveContexts")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Input", "Rebind")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Players", "SetJoinFilter")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Players", "SetAdminCommand")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Player", "GetIPAddress")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Player", "GetConnectionInfo")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Player", "SendNotice")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Players", "AddLocal")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Players", "RemoveLocal")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Players", "GetLocalPlayers")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Input", "ResetBindings")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Input", "GetBindings")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Input", "GetGlyph")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Input", "Rumble")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "AddMenuEntry")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "RemoveMenuEntry")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "GetMenuEntries")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "PressMenuEntry")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "SetLoadingScreen")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("UI", "GetLoadingScreen")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("UI", "Notify")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    property("SceneFrame", "ShowsWorld").added(),
    property("VideoFrame", "Asset").added(),
    property("VideoFrame", "Autoplay").added(),
    property("VideoFrame", "PlaybackSpeed").added(),
    property("VideoFrame", "PlaybackPosition").added(),
    property("VideoFrame", "Duration").added(),
    property("VideoFrame", "FrameRate").added(),
    property("VideoFrame", "Status").added(),
    property("VideoFrame", "LoadError").added(),
    property("VideoFrame", "VideoColor").added(),
    property("VideoFrame", "VideoTransparency").added(),
    property("VideoFrame", "ScaleType").added(),
    property("VideoFrame", "ResampleMode").added(),
    property("VideoFrame", "SoundGroup").added(),
    property("VideoFrame", "RolloffMinDistance").added(),
    property("VideoFrame", "RolloffMaxDistance").added(),
    property("VideoFrame", "RollOffMode").added(),
    event("VideoFrame", "Stopped").added(),
    event("VideoFrame", "LoadFailed").added(),
    property("Animation", "Clip").added(),
    property("SurfaceShader", "Source").added(),
    property("SurfaceShader", "CompileError").added(),
    property("SurfaceShader", "Compiled").added(),
    property("ParticleOperator", "Source").added(),
    property("ParticleOperator", "CompileError").added(),
    property("ParticleOperator", "Compiled").added(),
    property("GuiShader", "Source").added(),
    property("GuiShader", "CompileError").added(),
    property("GuiShader", "Compiled").added(),
    method("RemoteFunction", "InvokeServer").parallel(ThreadSafety::SerialOnly),
    method("RemoteFunction", "InvokeClient").parallel(ThreadSafety::SerialOnly),
    method("BindableEvent", "Fire").parallel(ThreadSafety::SerialOnly),
    method("BindableFunction", "Invoke").parallel(ThreadSafety::SerialOnly),
    method("Instance", "AddComponent")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Instance", "GetComponent")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Instance", "HasComponent")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Instance", "FindFirstChildWithComponent")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Instance", "RemoveComponent")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Instance", "GetComponents")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Instance", "GetComponentChangedSignal")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Instance", "GetReferencing")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    property("Component", "Name")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Component", "GetFields")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Component", "GetInstances")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    event("Component", "Added")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    event("Component", "Removed")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    event("Component", "Changed")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    property("ComponentHandle", "Instance")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("ComponentHandle", "Get")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("ComponentHandle", "Set")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Query", "with")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "without")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "isA")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "added")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "changed")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "removed")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "count")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "first")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "collect")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "within")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Query", "up")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Time", "GetSchedule")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Tags", "GetAddedSignal").parallel(ThreadSafety::SerialOnly),
    method("Tags", "GetRemovedSignal").parallel(ThreadSafety::SerialOnly),
    method("Log", "History").parallel(ThreadSafety::ReadParallel),
    method("Log", "Clear").parallel(ThreadSafety::SerialOnly),
    method("Tests", "Check").parallel(ThreadSafety::SerialOnly),
    method("Tests", "Fail").parallel(ThreadSafety::SerialOnly),
    method("Tests", "Finish").parallel(ThreadSafety::SerialOnly),
    method("Tests", "Summary").parallel(ThreadSafety::ReadParallel),
    method("History", "Undo").parallel(ThreadSafety::SerialOnly),
    method("History", "Redo").parallel(ThreadSafety::SerialOnly),
    method("LuaSourceContainer", "GetScripts").parallel(ThreadSafety::ReadParallel),
    method("Sound", "PlayAt")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    property("SoundGroup", "SendTo").added(),
    property("SoundGroup", "SendLevel").added(),
    property("SoundGroup", "DuckedBy").added(),
    property("SoundGroup", "DuckAmount").added(),
    property("SoundGroup", "DuckAttack").added(),
    property("SoundGroup", "DuckRelease").added(),
    method(GLOBALS, "json").added(),
    method("Storage", "Open").added(),
    method("Store", "Get").added(),
    method("Store", "Set").added(),
    method("Store", "Update").added(),
    method("Store", "Increment").added(),
    method("Store", "Delete").added(),
    event("Input", "Changed").added(),
    method("Instance", "ClearTags").added(),
    method("Tags", "GetAddedSignal").added(),
    method("Tags", "GetRemovedSignal").added(),
    event("GuiObject", "PointerEntered").added(),
    event("GuiObject", "PointerExited").added(),
    event("GuiObject", "PointerMoved").added(),
    event("GuiButton", "Activated").added(),
    event("GuiButton", "Pressed").added(),
    event("GuiButton", "Released").added(),
    property("TextLabel", "FontWeight").added(),
    property("TextLabel", "FontStyle").added(),
    method("Assets", "Preload").added(),
    method("Assets", "GetStatus").added(),
    method("Scenes", "Load")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "Change")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "Unload")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "Instantiate")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "Pool")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "Snapshot")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "Restore")
        .added()
        .parallel(ThreadSafety::SerialOnly),
    method("Scenes", "GetLoaded")
        .added()
        .parallel(ThreadSafety::ReadParallel),
    method("Scenes", "SceneOf")
        .added()
        .parallel(ThreadSafety::ReadParallel),
];
