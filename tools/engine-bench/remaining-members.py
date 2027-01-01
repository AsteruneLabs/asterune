#!/usr/bin/env python3
"""Run from the repository root; the paths are relative to it."""
import json,sys,collections
d=json.load(open('crates/game-core/tests/oracle/astra-api.json'))
classes={c['name']:c for c in d['classes']}
def chain(c):
    out=[]
    while c: out.append(c); c=classes.get(c,{}).get('superclass')
    return out
declared=collections.defaultdict(set)
for cls,names in json.load(open('target/declared-members.json')).items():
    declared[cls].update(names)
inst={m['name'] for m in classes['Instance']['members']}
now=json.load(open('crates/game-core/astra-api.json'))
now_classes={c['name']:c for c in now['classes']}
def now_chain(c):
    out=[]
    while c: out.append(c); c=now_classes.get(c,{}).get('superclass')
    return out
def still_there(cls,name):
    return any(name in {m['name'] for m in now_classes.get(x,{}).get('members',[])} for x in now_chain(cls))
ASTRA_ONLY = {
    ('Instance', 'AddComponent'): 'Astra component handles; a Rust game derives Component and reaches it through the ECS',
    ('Instance', 'GetComponent'): 'Astra component handles',
    ('Instance', 'GetComponentChangedSignal'): 'Astra component handles',
    ('Instance', 'GetComponents'): 'Astra component handles',
    ('Instance', 'GetReferencing'): 'Astra component handles',
    ('Instance', 'HasComponent'): 'Astra component handles',
    ('Instance', 'RemoveComponent'): 'Astra component handles',
    ('Instance', 'GetAttributeChangedSignal'): 'an Astra signal object keyed by name; Rust reads InstanceEvent::AttributeChanged',
    ('Instance', 'GetPropertyChangedSignal'): 'an Astra signal object keyed by name; Rust reads InstanceEvent::Changed',
    ('Instance', 'GetExecutionGroup'): 'Astra execution groups (VM threads)',
    ('Instance', 'WaitForChild'): 'yields the calling Astra thread',
    **{('Input', name): 'binds Astra callbacks; native systems read the World input log' for name in [
        'BindAction', 'BindActionAtPriority', 'CreateActionContext', 'GetActionButton', 'GetBoundActions',
        'SetActionDescription', 'SetActionImage', 'SetActionPosition', 'SetActionTitle', 'UnbindAction',
        'UnbindAllActions']},
    **{('Time', name): 'the script schedule (Astra callbacks per phase); Rust systems run in App stages' for name in [
        'BindRender', 'AfterPhysicsStep', 'PhysicsStep', 'GetSchedule', 'Update',
        'BeforeAnimation', 'Render', 'BeforeSimulation']},
    ('DataModel', 'BindToClose'): 'an Astra callback at shutdown',
    ('DataModel', 'OnClose'): 'an Astra callback at shutdown',
    **{('UI', name): 'core-script callbacks' for name in ['GetCore', 'RegisterGetCore', 'RegisterSetCore', 'SetCore']},
    ('BindableEvent', 'Event'): 'carries arbitrary Astra values between scripts',
    ('BindableEvent', 'Fire'): 'carries arbitrary Astra values between scripts',
    ('BindableFunction', 'Invoke'): 'carries arbitrary Astra values between scripts',
    ('BindableFunction', 'OnInvoke'): 'an Astra callback',
    **{('ExecutionGroup', name): 'Astra execution groups (VM threads and their messages)' for name in [
        'ExecutionMode', 'GetScripts', 'Message', 'OnMessage', 'OnMessageParallel']},
    **{('Tests', name): "the Astra test runner's" for name in [
        'Check', 'Checked', 'Checks', 'Fail', 'Failures', 'Finish', 'Finished', 'Input', 'Running', 'Summary']},
    **{('Scripts', name): "the VM's" for name in ['Error', 'GetRunningScriptCount', 'GetScriptStats']},
    **{('History', name): "Studio's undo history (plugins)" for name in [
        'CanRedo', 'CanUndo', 'Redo', 'RedoLabel', 'Redone', 'Undo', 'UndoLabel', 'Undone']},
    **{('PrefabService', name): "Studio's prefab links (plugins)" for name in [
        'ClearOverride', 'GetOverrides', 'GetSource', 'Instantiate', 'Link', 'SetOverride', 'Sync', 'SyncAll', 'Unlink']},
    **{('Selection', name): "Studio's selection (plugins)" for name in ['Get', 'SelectionChanged', 'Set']},
    **{('Reflection', name): 'the schema as Astra tables for plugins; Rust reads crate::api and asterune_api_meta' for name in [
        'CanParent', 'ClassIsA', 'GetAcceptedChildren', 'GetClass', 'GetClasses', 'GetFamilies', 'GetHome', 'GetThreadSafety']},
    ('ParticleEmitter', 'OnEmitRequested'): 'an Astra callback',
    **{(cls, name): "an Astra script's code and run settings (the VM restarts the script when they change); Rust reaches them by name (SceneEdit::set_property)" for cls, name in [
        ('Script', 'Source'), ('Script', 'RunsOn'), ('Script', 'StartsEarly'), ('ModuleScript', 'Source'),
        ('BaseScript', 'Disabled'), ('ComponentDefinition', 'Source'), ('System', 'Source')]},
    ('LuaSourceContainer', 'GetScripts'): 'Astra execution groups (VM threads)',
    **{('RemoteFunction', name): "an Astra callback or a call that yields the Astra thread until it returns; Rust answers with SceneEdit::answer_invocations/answer and calls with invoke_server" for name in [
        'OnServerInvoke', 'OnClientInvoke', 'InvokeServer', 'InvokeClient']},
    **{('Tags', name): 'an Astra signal object keyed by tag; Rust reads InstanceEvent::TagAdded/TagRemoved' for name in [
        'GetAddedSignal', 'GetRemovedSignal']},
    **{('DataModel', name): "Astra's way to reach a service (its userdata by name or a shortcut); Rust reaches each through its SceneRead/SceneEdit accessor (lighting(), players_service(), world_root()...)" for name in [
        'FindService', 'GetService', 'Lighting', 'Players', 'World']},
    **{('Log', name): "the Astra scripts' print/warn/error log; a Rust game logs through log/tracing and reads asterune::native::recent_log" for name in [
        'Clear', 'History', 'Message']},
}

by=collections.defaultdict(list)
for n,c in classes.items():
    ch=chain(n)
    dec=set().union(*[declared.get(x,set()) for x in ch])
    for m in c['members']:
        k=m['name']
        if n!='Instance' and k in inst: continue
        if k in dec: continue
        if not still_there(n,k): continue
        if any((x,k) in ASTRA_ONLY for x in chain(n)): continue
        by[k].append(n)
def lca(cs):
    chs=[chain(c) for c in cs]
    common=set(chs[0]).intersection(*map(set,chs[1:]))
    for x in chs[0]:
        if x in common: return x
groups=collections.defaultdict(list)
for k,cs in by.items():
    if k == 'GetExecutionGroup':
        groups['Instance'].append(k)
        continue
    l=lca(cs)
    if l in ('Instance',None) and len(cs)>1:
        for c in cs: groups[c].append(k)
    else: groups[l].append(k)
tot=sum(len(v) for v in groups.values())
if '--astra-only' in sys.argv:
    for (cls,name),why in sorted(ASTRA_ONLY.items()):
        print(f'{cls}.{name}: {why}')
    sys.exit()
print('distinct remaining members:',tot,f'(and {len(ASTRA_ONLY)} reviewed as Astra-only: --astra-only)')
for c,v in sorted(groups.items(),key=lambda x:-len(x[1]))[:int(sys.argv[1]) if len(sys.argv)>1 and sys.argv[1].isdigit() else 50]:
    print(len(v),c,' '.join(sorted(v))[:260])
