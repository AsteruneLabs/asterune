use super::{BindableEvent, Handle, RemoteEvent, RemoteFunction};
use super::{WorldEdit, WorldRead};
use crate::session::DataStoreRequestKind;
use crate::world::{
    BindableFired, DataStoreResult, HttpResult, InvocationReceived, InvocationResult,
    RemoteEventReceived,
};
pub use asterune_game_protocol::{Bytes, RemoteValue};

pub const GLOBAL_SCOPE: &str = "global";

macro_rules! service_reads {
    () => {
        pub fn data_store_results_since(&self, cursor: u64) -> (Vec<DataStoreResult>, u64) {
            let log = self.world.data_store_results();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn remote_events_since(&self, cursor: u64) -> (Vec<RemoteEventReceived>, u64) {
            let log = self.world.remote_events();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn bindable_fires_since(&self, cursor: u64) -> (Vec<BindableFired>, u64) {
            let log = self.world.bindable_fires();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn invocations_since(&self, cursor: u64) -> (Vec<InvocationReceived>, u64) {
            let log = self.world.invocations();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn invocation_results_since(&self, cursor: u64) -> (Vec<InvocationResult>, u64) {
            let log = self.world.invocation_results();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn tween_events_since(
            &self,
            cursor: u64,
        ) -> (Vec<crate::world::tweens::TweenEvent>, u64) {
            let log = self.world.tween_events();
            (log.since(cursor).copied().collect(), log.end())
        }

        pub fn path_events_since(&self, cursor: u64) -> (Vec<crate::world::paths::PathEvent>, u64) {
            let log = self.world.path_events();
            (log.since(cursor).copied().collect(), log.end())
        }

        pub fn path(
            &self,
            path: crate::world::paths::PathId,
        ) -> Option<&crate::world::paths::Path> {
            self.world.path(path)
        }

        pub fn content_events_since(
            &self,
            cursor: u64,
        ) -> (Vec<crate::world::content::ContentPreloaded>, u64) {
            let log = self.world.content_events();
            (log.since(cursor).copied().collect(), log.end())
        }

        pub fn terrain_job_events_since(
            &self,
            cursor: u64,
        ) -> (Vec<crate::world::terrain_jobs::TerrainJobEvent>, u64) {
            let log = self.world.terrain_job_events();
            (log.since(cursor).copied().collect(), log.end())
        }

        pub fn http_results_since(&self, cursor: u64) -> (Vec<HttpResult>, u64) {
            let log = self.world.http_results();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn http_stream_events_since(
            &self,
            cursor: u64,
        ) -> (Vec<crate::world::HttpStreamEvent>, u64) {
            let log = self.world.http_stream_events();
            (log.since(cursor).cloned().collect(), log.end())
        }

        pub fn web_socket_events_since(
            &self,
            cursor: u64,
        ) -> (Vec<crate::world::WebSocketEvent>, u64) {
            let log = self.world.web_socket_events();
            (log.since(cursor).cloned().collect(), log.end())
        }
    };
}

impl WorldRead<'_> {
    service_reads!();
}

impl WorldEdit<'_> {
    service_reads!();

    pub fn data_store_get(&mut self, store: &str, key: &str) -> u64 {
        self.world
            .request_data_store(store, GLOBAL_SCOPE, key, DataStoreRequestKind::Get)
    }

    pub fn data_store_set(&mut self, store: &str, key: &str, value: serde_json::Value) -> u64 {
        self.world.request_data_store(
            store,
            GLOBAL_SCOPE,
            key,
            DataStoreRequestKind::Set { value },
        )
    }

    pub fn data_store_increment(&mut self, store: &str, key: &str, delta: i64) -> u64 {
        self.world.request_data_store(
            store,
            GLOBAL_SCOPE,
            key,
            DataStoreRequestKind::Increment { delta },
        )
    }

    pub fn data_store_delete(&mut self, store: &str, key: &str) -> u64 {
        self.world
            .request_data_store(store, GLOBAL_SCOPE, key, DataStoreRequestKind::Delete)
    }

    pub fn fire_bindable(
        &mut self,
        event: Handle<BindableEvent>,
        arguments: impl super::IntoRemoteArgs,
    ) -> Result<(), super::WorldError> {
        let id = super::handle::resolve(self.world, event)?;
        self.world
            .fire_bindable(id, arguments.into_remote_args(), 0);
        Ok(())
    }

    pub fn invoke_bindable(
        &mut self,
        function: Handle<super::BindableFunction>,
        arguments: impl super::IntoRemoteArgs,
    ) -> Result<u64, super::WorldError> {
        let id = super::handle::resolve(self.world, function)?;
        Ok(self.world.invoke_bindable(id, arguments.into_remote_args()))
    }

    pub fn fire_server(
        &mut self,
        remote: Handle<RemoteEvent>,
        arguments: impl super::IntoRemoteArgs,
    ) -> Result<(), super::WorldError> {
        let id = super::handle::resolve(self.world, remote)?;
        super::RemoteEventMut::unchecked(self.world, id)
            .fire_server(super::RemoteArguments(arguments.into_remote_args()))
    }

    pub fn fire_client(
        &mut self,
        remote: Handle<RemoteEvent>,
        player: i64,
        arguments: impl super::IntoRemoteArgs,
    ) -> Result<(), super::WorldError> {
        let id = super::handle::resolve(self.world, remote)?;
        super::RemoteEventMut::unchecked(self.world, id).fire_client(
            super::PlayerId(player),
            super::RemoteArguments(arguments.into_remote_args()),
        )
    }

    pub fn fire_all_clients(
        &mut self,
        remote: Handle<RemoteEvent>,
        arguments: impl super::IntoRemoteArgs,
    ) -> Result<(), super::WorldError> {
        let id = super::handle::resolve(self.world, remote)?;
        super::RemoteEventMut::unchecked(self.world, id)
            .fire_all_clients(super::RemoteArguments(arguments.into_remote_args()))
    }

    pub fn answer_invocations(&mut self, remote: Handle<RemoteFunction>) {
        self.world.answer_invocations(remote.id());
    }

    pub fn answer(&mut self, call: u64, result: Result<Vec<RemoteValue>, String>) {
        self.world.answer_invocation(call, result);
    }

    pub fn invoke_server(
        &mut self,
        remote: Handle<RemoteFunction>,
        arguments: Vec<RemoteValue>,
    ) -> u64 {
        self.world.invoke_server(remote.id(), arguments)
    }

    pub fn tween<T: super::Class>(
        &mut self,
        target: Handle<T>,
        info: crate::world::tweens::TweenInfo,
        goals: Vec<(&str, crate::world::tweens::TweenValue)>,
    ) -> Result<crate::world::tweens::TweenId, super::WorldError> {
        let id = super::handle::resolve(self.world, target)?;
        self.world
            .start_tween(
                id,
                info,
                goals
                    .into_iter()
                    .map(|(name, value)| (name.to_owned(), value))
                    .collect(),
            )
            .map_err(|reason| super::WorldError::Invalid {
                property: "tween",
                reason,
            })
    }

    pub fn pause_tween(&mut self, tween: crate::world::tweens::TweenId) {
        self.world.pause_tween(tween);
    }

    pub fn cancel_tween(&mut self, tween: crate::world::tweens::TweenId) {
        self.world.cancel_tween(tween);
    }

    pub fn preload_content(
        &mut self,
        content_ids: &[String],
    ) -> Result<Option<u64>, super::WorldError> {
        self.world
            .preload_content(content_ids)
            .map_err(|reason| super::WorldError::Invalid {
                property: "content",
                reason,
            })
    }

    pub fn asset_status(&mut self, content_id: &str) -> crate::world::content::AssetStatus {
        self.world.asset_status(content_id)
    }

    pub fn cached_content(&mut self, content_id: &str) -> Option<crate::session::ContentResponse> {
        self.world.cached_content(content_id)
    }
}

impl WorldEdit<'_> {
    pub fn create_path(
        &mut self,
        agent: crate::world::navigation::NavAgent,
    ) -> crate::world::paths::PathId {
        self.world.create_path(agent)
    }

    pub fn compute_path(
        &mut self,
        path: crate::world::paths::PathId,
        start: glam::Vec3,
        finish: glam::Vec3,
    ) -> Option<crate::world::paths::PathRequestId> {
        let request = self.world.compute_path(path, start, finish)?;
        self.world.release_path_request(request);
        Some(request)
    }

    pub fn replan_path(
        &mut self,
        path: crate::world::paths::PathId,
        from: Option<glam::Vec3>,
    ) -> Option<crate::world::paths::PathRequestId> {
        let request = self.world.replan_path(path, from)?;
        self.world.release_path_request(request);
        Some(request)
    }

    pub fn cancel_path_request(&mut self, request: crate::world::paths::PathRequestId) {
        self.world.cancel_path_request(request);
    }

    pub fn set_path_progress(&mut self, path: crate::world::paths::PathId, progress: usize) {
        self.world.set_path_progress(path, progress);
    }

    pub fn watch_path(&mut self, path: crate::world::paths::PathId, auto_replan: bool) {
        self.world.watch_path_blocking(path);
        self.world.set_path_auto_replan(path, auto_replan);
    }

    pub fn release_path(&mut self, path: crate::world::paths::PathId) {
        self.world.release_path(path);
    }
}

impl WorldEdit<'_> {
    pub fn edit_terrain_async(
        &mut self,
        terrain: crate::instance::InstanceId,
        edit: crate::world::terrain_jobs::FieldEdit,
    ) -> crate::world::terrain_jobs::TerrainJobId {
        let job = self.world.start_terrain_edit(terrain, edit);
        self.world.release_terrain_job(job);
        job
    }

    pub fn cancel_terrain_job(&mut self, job: crate::world::terrain_jobs::TerrainJobId) {
        self.world.cancel_terrain_job(job);
    }
}
