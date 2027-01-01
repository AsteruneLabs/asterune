use crate::session::{DataStoreRequestKind, DataStoreRequestMessage, DataStoreResponse};
use crate::world::model::{EventLog, World};

#[derive(Clone, Debug, PartialEq)]
pub struct DataStoreResult {
    pub call: u64,
    pub result: Result<DataStoreResponse, String>,
}

#[derive(Debug, Default)]
pub(crate) struct DataStores {
    next: u64,
    outbox: Vec<DataStoreRequestMessage>,
    results: EventLog<DataStoreResult>,
}

impl World {
    pub fn request_data_store(
        &mut self,
        store: &str,
        scope: &str,
        key: &str,
        kind: DataStoreRequestKind,
    ) -> u64 {
        let place_id = self.places().place_id();
        let stores = &mut self.data_stores;
        stores.next += 1;
        stores.outbox.push(DataStoreRequestMessage {
            call_id: stores.next,
            place_id,
            store_name: store.to_owned(),
            scope: scope.to_owned(),
            key: key.to_owned(),
            kind,
        });
        stores.next
    }

    pub fn drain_data_store_requests(&mut self) -> Vec<DataStoreRequestMessage> {
        std::mem::take(&mut self.data_stores.outbox)
    }

    pub fn complete_data_store_request(
        &mut self,
        call: u64,
        result: Result<DataStoreResponse, String>,
    ) {
        self.data_stores
            .results
            .push(DataStoreResult { call, result });
    }

    pub fn data_store_results(&self) -> &EventLog<DataStoreResult> {
        &self.data_stores.results
    }

    pub(crate) fn begin_frame_data_stores(&mut self) {
        self.data_stores.results.begin_frame();
        self.begin_frame_http();
    }
}
