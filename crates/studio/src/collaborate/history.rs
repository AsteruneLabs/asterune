use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use asterune_collaborate_protocol::clash::{Key, Stamp};
use asterune_collaborate_protocol::wire::{Burst, HistoryResult, ServerMsg, Version};
use asterune_collaborate_protocol::{RecordId, State};

pub(crate) const PAGE: u32 = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub account: Option<u64>,
    pub record: Option<RecordId>,
}

#[derive(Clone)]
pub(crate) enum Past {
    Fetching,
    Ready(Arc<State>),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct History {
    pub filter: Filter,
    /// Newest first.
    pub bursts: Vec<Burst>,
    pub versions: Vec<Version>,
    pub more: bool,
    older: Option<u64>,
    pub asking: bool,
    asks: std::collections::VecDeque<u64>,
    generation: u64,
    pub blame: HashMap<RecordId, Vec<(Key, Stamp)>>,
    pub pasts: BTreeMap<u64, Past>,
    used: HashMap<u64, u64>,
    clock: u64,
    pub previewing: Option<u64>,
    pub lock_before: Option<Option<String>>,
    pub preview_scene: Option<String>,
    pub revision: u64,
}

impl History {
    pub(crate) fn take(&mut self, message: &ServerMsg) -> bool {
        let ServerMsg::History(result) = message else {
            return false;
        };
        match result {
            HistoryResult::Timeline {
                bursts,
                versions,
                older,
            } => {
                let current = self.asks.pop_front() == Some(self.generation);
                self.asking = self.asks.contains(&self.generation);
                self.keep_versions(versions);
                if !current {
                    self.revision += 1;
                    return true;
                }
                let known: BTreeSet<u64> =
                    self.bursts.iter().map(|burst| burst.first_seq).collect();
                self.older = *older;
                self.more = older.is_some();
                for burst in bursts {
                    if !known.contains(&burst.first_seq) {
                        self.bursts.push(burst.clone());
                    }
                }
                self.bursts
                    .sort_by_key(|burst| std::cmp::Reverse(burst.last_seq));
            }
            HistoryResult::Blame { id, fields } => {
                self.blame.insert(*id, fields.clone());
            }
            HistoryResult::Versions(versions) => {
                self.versions.clear();
                self.keep_versions(versions);
            }
            HistoryResult::Saved(version) => self.keep_versions(std::slice::from_ref(version)),
            HistoryResult::Entry(_) => {}
        }
        self.revision += 1;
        true
    }

    fn keep_versions(&mut self, versions: &[Version]) {
        for version in versions {
            match self.versions.iter_mut().find(|kept| kept.id == version.id) {
                Some(kept) => *kept = version.clone(),
                None => self.versions.push(version.clone()),
            }
        }
        self.versions
            .sort_by_key(|version| std::cmp::Reverse(version.seq));
    }

    pub(crate) fn refilter(&mut self, filter: Filter) {
        self.filter = filter;
        self.clear_rows();
    }

    pub(crate) fn oldest(&self) -> Option<u64> {
        self.older
    }

    pub(crate) fn stale(&mut self) {
        self.clear_rows();
        self.blame.clear();
    }

    fn clear_rows(&mut self) {
        self.bursts.clear();
        self.more = false;
        self.older = None;
        self.generation += 1;
        self.asking = false;
        self.revision += 1;
    }

    pub(crate) fn asked(&mut self) {
        self.asks.push_back(self.generation);
        self.asking = true;
    }

    pub(crate) fn not_asked(&mut self) {
        self.asks.pop_back();
        self.asking = self.asks.contains(&self.generation);
    }

    pub(crate) fn disconnected(&mut self) {
        self.asks.clear();
        self.asking = false;
    }

    pub(crate) fn past(&self, seq: u64) -> Option<&Past> {
        self.pasts.get(&seq)
    }

    pub(crate) fn want_past(&mut self, seq: u64) {
        self.clock += 1;
        self.used.insert(seq, self.clock);
    }

    pub(crate) fn fetched(&mut self, seq: u64, result: Result<State, String>) {
        self.pasts.insert(
            seq,
            match result {
                Ok(state) => Past::Ready(Arc::new(state)),
                Err(error) => Past::Failed(error),
            },
        );
        self.want_past(seq);
        const KEPT: usize = 4;
        while self
            .pasts
            .values()
            .filter(|past| !matches!(past, Past::Fetching))
            .count()
            > KEPT
        {
            let Some(least) = self
                .pasts
                .iter()
                .filter(|(at, past)| {
                    !matches!(past, Past::Fetching) && **at != seq && self.previewing != Some(**at)
                })
                .map(|(at, _)| *at)
                .min_by_key(|at| self.used.get(at).copied().unwrap_or(0))
            else {
                break;
            };
            self.pasts.remove(&least);
            self.used.remove(&least);
        }
        self.revision += 1;
    }
}

pub(crate) fn line_clients(text: &str, runs: &[(u32, u64)]) -> Vec<u64> {
    let mut out = Vec::new();
    let mut counts: Vec<(u64, u32)> = Vec::new();
    let mut run = 0usize;
    let mut used = 0u32;
    let finish = |counts: &mut Vec<(u64, u32)>, out: &mut Vec<u64>| {
        let mut best: Option<(u64, u32)> = None;
        for (client, count) in counts.iter() {
            if best.is_none_or(|(_, most)| *count > most) {
                best = Some((*client, *count));
            }
        }
        out.push(best.map_or(0, |(client, _)| client));
        counts.clear();
    };
    for byte in text.bytes() {
        while run < runs.len() && used >= runs[run].0 {
            run += 1;
            used = 0;
        }
        let client = runs.get(run).map_or(0, |(_, client)| *client);
        used += 1;
        match counts.iter_mut().find(|(kept, _)| *kept == client) {
            Some((_, count)) => *count += 1,
            None => counts.push((client, 1)),
        }
        if byte == b'\n' {
            finish(&mut counts, &mut out);
        }
    }
    finish(&mut counts, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use asterune_collaborate_protocol::Author;

    fn burst(first: u64, last: u64) -> Burst {
        Burst {
            author: Author {
                account: 1,
                device: 1,
                agent: None,
            },
            first_seq: first,
            last_seq: last,
            start_ms: first,
            end_ms: last,
            labels: vec![("Move".into(), 1)],
            records: Vec::new(),
            files: Vec::new(),
            ops: 1,
        }
    }

    fn page(bursts: Vec<Burst>, older: Option<u64>) -> ServerMsg {
        ServerMsg::History(HistoryResult::Timeline {
            bursts,
            versions: Vec::new(),
            older,
        })
    }

    #[test]
    fn history_pages_merge_newest_first_without_duplicates() {
        let mut history = History::default();
        history.asked();
        history.take(&page(vec![burst(9, 10), burst(5, 8)], Some(5)));
        assert!(history.more);
        history.asked();
        history.take(&page(vec![burst(5, 8), burst(1, 4)], None));
        let firsts: Vec<u64> = history.bursts.iter().map(|burst| burst.first_seq).collect();
        assert_eq!(firsts, [9, 5, 1]);
        assert!(!history.more);
        assert!(!history.asking);
    }

    #[test]
    fn short_page_reports_remaining_entries() {
        let mut history = History::default();
        history.asked();
        history.take(&page(vec![burst(4000, 5000)], Some(2600)));
        assert!(history.more);
        assert_eq!(history.oldest(), Some(2600));
    }

    #[test]
    fn stale_page_request_discards_response() {
        let mut history = History::default();
        history.asked();
        history.stale();
        assert!(!history.asking, "the newest page can be asked again");
        history.asked();
        history.take(&page(vec![burst(5, 8)], Some(5)));
        assert!(history.bursts.is_empty());
        assert!(history.asking);
        history.take(&page(vec![burst(9, 10)], None));
        let firsts: Vec<u64> = history.bursts.iter().map(|burst| burst.first_seq).collect();
        assert_eq!(firsts, [9]);
        assert!(!history.asking);
    }

    #[test]
    fn line_attribution_uses_majority_author() {
        assert_eq!(line_clients("ab\ncd\n", &[(4, 7), (2, 9)]), [7, 9, 0]);
        assert_eq!(line_clients("ab\ncde", &[(4, 7), (2, 9)]), [7, 9]);
        assert_eq!(line_clients("", &[]), [0]);
    }

    #[test]
    fn history_cache_keeps_four_snapshots() {
        let mut history = History::default();
        for seq in 1..=6 {
            history.fetched(seq, Ok(State::new(1)));
        }
        assert_eq!(
            history.pasts.keys().copied().collect::<Vec<_>>(),
            [3, 4, 5, 6]
        );
    }

    #[test]
    fn history_cache_retains_last_fetched_older_snapshot() {
        let mut history = History::default();
        for seq in [800, 790, 780, 770, 500] {
            history.want_past(seq);
            history.fetched(seq, Ok(State::new(1)));
        }
        assert!(matches!(history.past(500), Some(Past::Ready(_))));
        assert_eq!(
            history.pasts.keys().copied().collect::<Vec<_>>(),
            [500, 770, 780, 790]
        );
        // One looked at again outlives the rest.
        history.want_past(790);
        history.fetched(100, Ok(State::new(1)));
        assert_eq!(
            history.pasts.keys().copied().collect::<Vec<_>>(),
            [100, 500, 770, 790]
        );
    }
}
