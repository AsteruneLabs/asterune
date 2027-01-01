use mlua::{Function, Lua, MultiValue, Thread, ThreadStatus, Value, Variadic};

use crate::scripting::context::{Ctx, VmThread};
use crate::scripting::parallel::groups::{ParallelWork, current_group, inherit_group, tag_group};
use crate::scripting::script_identity::{
    current_identity, current_run, function_run, inherit_identity, tag_identity, tag_run,
    tagged_identity, tagged_run,
};

fn task_thread(lua: &Lua, target: Value, member: &str) -> mlua::Result<VmThread> {
    match target {
        Value::Function(callback) => {
            let thread = lua.create_thread(callback.clone())?;
            inherit_identity(lua, &thread, &callback);
            inherit_group(lua, &thread, &callback);
            Ok(VmThread::new(lua, thread))
        }
        Value::Thread(thread) => {
            if tagged_identity(lua, thread.clone()).is_none() {
                tag_identity(lua, thread.clone(), current_identity(lua));
                tag_group(lua, thread.clone(), current_group(lua));
            }
            if tagged_run(lua, thread.clone()).is_none() {
                tag_run(lua, thread.clone(), current_run(lua));
            }
            Ok(VmThread::new(lua, thread))
        }
        other => Err(mlua::Error::runtime(format!(
            "task.{member} expects a function or a thread, got {}",
            other.type_name()
        ))),
    }
}

pub(super) fn install_task_library(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    let task = lua.create_table()?;

    let spawn_ctx = ctx.clone();
    task.set(
        "spawn",
        lua.create_function(move |lua, (target, arguments): (Value, Variadic<Value>)| {
            let thread = task_thread(lua, target, "spawn")?;
            spawn_ctx.resume_thread(thread.clone(), MultiValue::from_iter(arguments));
            Ok(thread.thread.clone())
        })?,
    )?;

    let defer_scheduler = ctx.scheduler.clone();
    task.set(
        "defer",
        lua.create_function(move |lua, (target, arguments): (Value, Variadic<Value>)| {
            let thread = task_thread(lua, target, "defer")?;
            defer_scheduler
                .borrow_mut()
                .deferred
                .push((thread.clone(), arguments.into_iter().collect()));
            Ok(thread.thread.clone())
        })?,
    )?;

    let delay_scheduler = ctx.scheduler.clone();
    task.set(
        "delay",
        lua.create_function(
            move |lua, (seconds, target, arguments): (f64, Value, Variadic<Value>)| {
                let thread = task_thread(lua, target, "delay")?;
                let mut scheduler = delay_scheduler.borrow_mut();
                let now = scheduler.time;
                scheduler.sleep(
                    thread.clone(),
                    now + seconds.max(0.0),
                    now,
                    arguments.into_iter().collect(),
                );
                Ok(thread.thread.clone())
            },
        )?,
    )?;

    task.set("wait", globals.get::<Function>("__asterune_wait")?)?;

    let cancel_ctx = ctx.clone();
    task.set(
        "cancel",
        lua.create_function(move |_, thread: Thread| {
            if cancel_ctx.cancel_task(&thread) {
                return Ok(());
            }
            if thread.status() == ThreadStatus::Resumable {
                return Err(mlua::Error::runtime(
                    "task.cancel: the thread is suspended but not scheduled, so there is \
                     nothing to cancel",
                ));
            }
            Ok(())
        })?,
    )?;

    globals.set("task", task)?;
    own_coroutines(lua, globals)?;
    Ok(())
}

fn own_coroutines(lua: &Lua, globals: &mlua::Table) -> mlua::Result<()> {
    let Ok(coroutine) = globals.get::<mlua::Table>("coroutine") else {
        return Ok(());
    };
    let owner =
        |lua: &Lua, function: &Function| function_run(lua, function).or_else(|| current_run(lua));
    let create: Function = coroutine.get("create")?;
    coroutine.set(
        "create",
        lua.create_function(move |lua, function: Function| {
            let thread: Thread = create.call(function.clone())?;
            tag_run(lua, thread.clone(), owner(lua, &function));
            Ok(thread)
        })?,
    )?;
    let wrap: Function = coroutine.get("wrap")?;
    coroutine.set(
        "wrap",
        lua.create_function(move |lua, function: Function| {
            let wrapped: Function = wrap.call(function.clone())?;
            tag_run(lua, wrapped.clone(), owner(lua, &function));
            Ok(wrapped)
        })?,
    )?;
    Ok(())
}

impl Ctx {
    fn cancel_task(&self, thread: &Thread) -> bool {
        let key = thread.to_pointer() as usize;
        let is_it = |candidate: &VmThread| candidate.key() == key;
        let mut found = false;
        {
            let mut scheduler = self.scheduler.borrow_mut();
            let before = scheduler.sleeping.len();
            scheduler
                .sleeping
                .retain(|sleeping| !is_it(&sleeping.thread));
            found |= scheduler.sleeping.len() != before;
            let before = scheduler.deferred.len();
            scheduler.deferred.retain(|(queued, _)| !is_it(queued));
            found |= scheduler.deferred.len() != before;
        }
        if let Some(hub) = self.signal_waits.borrow_mut().remove(&key) {
            hub.borrow_mut().waiters.retain(|waiter| !is_it(waiter));
            found = true;
        }
        {
            let mut waits = self.pending_child_waits.borrow_mut();
            let before = waits.len();
            waits.retain(|wait| !is_it(&wait.thread));
            found |= waits.len() != before;
        }
        {
            let mut pending = self.pending_http.borrow_mut();
            let cancelled: Vec<u64> = pending
                .iter()
                .filter(|(_, parked)| is_it(parked))
                .map(|(id, _)| *id)
                .collect();
            for id in &cancelled {
                pending.remove(id);
                self.world.borrow_mut().cancel_http(*id);
            }
            found |= !cancelled.is_empty();
        }
        for pending in [&self.pending_invocations, &self.pending_content_preloads] {
            let mut pending = pending.borrow_mut();
            let before = pending.len();
            pending.retain(|_, parked| !is_it(parked));
            found |= pending.len() != before;
        }
        {
            let mut pending = self.pending_data_stores.borrow_mut();
            let cancelled: Vec<u64> = pending
                .iter()
                .filter(|(_, parked)| is_it(parked))
                .map(|(id, _)| *id)
                .collect();
            for id in &cancelled {
                pending.remove(id);
                self.data_store_operations.borrow_mut().remove(id);
            }
            found |= !cancelled.is_empty();
        }
        {
            let mut queued = self.parallel.queued.borrow_mut();
            for work in queued.values_mut() {
                let before = work.len();
                work.retain(|item| !matches!(item, ParallelWork::Resume(parked) if is_it(parked)));
                found |= work.len() != before;
            }
            let mut resynchronizing = self.parallel.resynchronizing.borrow_mut();
            let before = resynchronizing.len();
            resynchronizing.retain(|parked| !is_it(parked));
            found |= resynchronizing.len() != before;
        }
        found
    }
}
