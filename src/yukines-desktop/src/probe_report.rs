//! Stable case identifiers are shared across hosts. A skipped capability
//! never counts as a passed check, even if all available checks passed.
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    Skip,
}

#[derive(Serialize)]
pub struct Case {
    pub status: Verdict,
    pub detail: String,
}

/// A single invocation. No process-wide state is shared between probes.
#[derive(Default, Serialize)]
#[serde(transparent)]
pub struct Cases(BTreeMap<String, Case>);

impl Cases {
    fn record(&mut self, id: &str, status: Verdict, detail: impl Into<String>) {
        use std::collections::btree_map::Entry;
        match self.0.entry(id.to_owned()) {
            Entry::Vacant(entry) => {
                entry.insert(Case {
                    status,
                    detail: detail.into(),
                });
            }
            Entry::Occupied(mut entry) => {
                entry.insert(Case {
                    status: Verdict::Fail,
                    detail: "Duplicate probe case ID".into(),
                });
            }
        }
    }

    pub fn check(&mut self, id: &str, passed: bool, detail: impl Into<String>) {
        self.record(
            id,
            if passed { Verdict::Pass } else { Verdict::Fail },
            detail,
        );
    }

    pub fn pass(&mut self, id: &str, detail: impl Into<String>) {
        self.record(id, Verdict::Pass, detail);
    }

    pub fn skip(&mut self, id: &str, reason: impl Into<String>) {
        self.record(id, Verdict::Skip, reason);
    }

    pub fn count(&self, verdict: Verdict) -> usize {
        self.0
            .values()
            .filter(|case| case.status == verdict)
            .count()
    }

    pub fn verdict(&self) -> Verdict {
        if self.count(Verdict::Fail) > 0 {
            Verdict::Fail
        } else if self.count(Verdict::Pass) > 0 {
            Verdict::Pass
        } else {
            Verdict::Skip
        }
    }
}
