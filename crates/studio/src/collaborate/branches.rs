use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use asterune_collaborate_protocol::client::TokenStore;
use asterune_collaborate_protocol::merge::{Change, ChangeKey, changes};
use asterune_collaborate_protocol::wire::{BranchInfo, ServerMsg};
use asterune_collaborate_protocol::{RegionKey, State};

pub(crate) struct Fetched {
    pub base: State,
    pub branch: State,
    pub seq: u64,
    pub deltas: Vec<(RegionKey, Vec<u8>)>,
}

pub(crate) enum ReviewState {
    Fetching(Receiver<Result<Fetched, String>>),
    Ready(Box<Fetched>),
    Failed(String),
}

pub(crate) struct Review {
    pub branch: String,
    pub state: ReviewState,
    pub skipped: BTreeSet<ChangeKey>,
    pub after: bool,
    pub listed: Vec<Change>,
    pub listed_at: u64,
}

impl Review {
    pub(crate) fn fetched(&self) -> Option<&Fetched> {
        match &self.state {
            ReviewState::Ready(fetched) => Some(fetched),
            _ => None,
        }
    }

    pub(crate) fn changes(&mut self, parent: &State, revision: u64) -> &[Change] {
        if let ReviewState::Ready(fetched) = &self.state
            && (self.listed_at != revision || self.listed.is_empty())
        {
            self.listed = changes(&fetched.base, &fetched.branch, parent);
            self.listed_at = revision;
        }
        &self.listed
    }

    pub(crate) fn accepted(&self) -> Vec<ChangeKey> {
        self.listed
            .iter()
            .map(|change| change.key.clone())
            .filter(|key| !self.skipped.contains(key))
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Branches {
    pub list: Vec<BranchInfo>,
    pub making: Option<String>,
    pub asked: Option<String>,
    pub review: Option<Review>,
    pub error: Option<String>,
    pub merged: Option<(String, u64)>,
    pub deleting: Option<String>,
    pub review_next: Option<String>,
    pub revision: u64,
}

impl Branches {
    pub(crate) fn take(&mut self, message: &ServerMsg) -> bool {
        match message {
            ServerMsg::Branches(list) => {
                self.list = list.clone();
                if self
                    .deleting
                    .as_ref()
                    .is_some_and(|name| !list.iter().any(|branch| &branch.name == name))
                {
                    self.deleting = None;
                }
            }
            ServerMsg::Branched(info) => {
                self.asked = None;
                if !self.list.iter().any(|branch| branch.name == info.name) {
                    self.list.push(info.clone());
                }
            }
            ServerMsg::Error(text) if self.asked.is_some() || self.deleting.is_some() => {
                self.asked = None;
                self.deleting = None;
                self.error = Some(text.clone());
                self.revision += 1;
                return false;
            }
            _ => return false,
        }
        self.revision += 1;
        true
    }

    pub(crate) fn info(&self, name: &str) -> Option<&BranchInfo> {
        self.list.iter().find(|branch| branch.name == name)
    }

    pub(crate) fn review(
        &mut self,
        tokens: Arc<TokenStore>,
        project: &str,
        branch: &BranchInfo,
        text_client: u64,
    ) {
        let (send, receive) = channel();
        let (project, name) = (project.to_owned(), branch.name.clone());
        let base_seq = branch.merged_seq.max(branch.fork_seq);
        let spawned = asterune_platform::thread::Builder::new()
            .name("collaborate-merge".into())
            .spawn(move || {
                let fetch = || -> Result<Fetched, String> {
                    let token = tokens.access().map_err(|error| error.to_string())?;
                    let api = tokens.api();
                    let (base, _) = api
                        .state_at(&token, &project, &name, base_seq, text_client)
                        .map_err(|error| error.to_string())?;
                    let (branch, seq) = api
                        .state_at(&token, &project, &name, i64::MAX as u64, text_client)
                        .map_err(|error| error.to_string())?;
                    let deltas = api
                        .regions(&token, &project, &name, base_seq, seq)
                        .map_err(|error| error.to_string())?
                        .into_iter()
                        .map(|(_, region, delta)| (region, delta))
                        .collect();
                    Ok(Fetched {
                        base,
                        branch,
                        seq,
                        deltas,
                    })
                };
                let _ = send.send(fetch());
            });
        let state = match spawned {
            Ok(_) => ReviewState::Fetching(receive),
            Err(error) => ReviewState::Failed(error.to_string()),
        };
        self.review = Some(Review {
            branch: branch.name.clone(),
            state,
            skipped: BTreeSet::new(),
            after: false,
            listed: Vec::new(),
            listed_at: u64::MAX,
        });
        self.revision += 1;
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some(review) = &mut self.review else {
            return false;
        };
        let ReviewState::Fetching(receive) = &review.state else {
            return false;
        };
        let state = match receive.try_recv() {
            Ok(Ok(fetched)) => ReviewState::Ready(Box::new(fetched)),
            Ok(Err(error)) => ReviewState::Failed(error),
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                ReviewState::Failed("Failed to fetch branch".into())
            }
        };
        review.state = state;
        review.listed.clear();
        self.revision += 1;
        true
    }
}
