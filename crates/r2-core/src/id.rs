use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

macro_rules! define_id {
    ($name:ident, $prefix:literal) => {
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new() -> Self {
                Self(format!("{}-{}", $prefix, Uuid::now_v7()))
            }

            pub fn from_raw(raw: impl Into<String>) -> Self {
                Self(raw.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

define_id!(ProjectId, "prj");
define_id!(MemberId, "mem");
define_id!(SpecRevisionId, "spec");
define_id!(SprintId, "spr");
define_id!(TaskId, "task");
define_id!(AttemptId, "att");
define_id!(ApprovalId, "apr");
define_id!(ReservationId, "res");
define_id!(WorkerId, "wrk");
define_id!(LeaseId, "lse");
define_id!(ArtifactId, "art");
define_id!(ReviewPacketId, "rev");
define_id!(SleepPlanId, "slp");
define_id!(SleepSessionId, "sls");
define_id!(PaperId, "pap");
define_id!(SearchLogId, "srch");
define_id!(HypothesisId, "hyp");
define_id!(ProtocolId, "prt");
define_id!(ExperimentRunId, "run");
define_id!(ClaimId, "clm");
define_id!(EventId, "evt");
define_id!(AdapterId, "adp");
define_id!(SourceId, "src");
define_id!(BudgetAccountId, "acc");

/// Strongly typed UTC timestamp (INV-02, §6.2).
pub type Timestamp = DateTime<Utc>;

/// Content / canonical payload SHA-256 hex digest.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sha256Hash(pub String);

impl Sha256Hash {
    pub fn from_hex(hex_str: impl Into<String>) -> Result<Self, String> {
        let s = hex_str.into();
        if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("invalid sha256 hex digest: {s}"));
        }
        Ok(Self(s.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Sha256Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Integer USD micro-units (1 USD = 1_000_000 micros). Avoids binary float drift (§6.2).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct UsdMicros(pub u64);

impl UsdMicros {
    pub const ZERO: Self = Self(0);

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        self.0.checked_add(rhs.0).map(Self)
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        self.0.checked_sub(rhs.0).map(Self)
    }

    pub fn format_usd(self) -> String {
        let dollars = self.0 / 1_000_000;
        let cents = (self.0 % 1_000_000) / 10_000;
        format!("${dollars}.{cents:02}")
    }
}

/// Deterministic clock abstraction enabling fake-clock testing (R2-008).
pub trait Clock: Send + Sync {
    fn now_utc(&self) -> Timestamp;
}

#[derive(Clone, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_utc(&self) -> Timestamp {
        Utc::now()
    }
}

#[derive(Clone, Debug)]
pub struct FakeClock {
    current: Arc<Mutex<Timestamp>>,
}

impl FakeClock {
    pub fn new(start: Timestamp) -> Self {
        Self {
            current: Arc::new(Mutex::new(start)),
        }
    }

    pub fn advance_secs(&self, secs: i64) {
        let mut guard = self.current.lock().expect("fake clock poisoned");
        *guard += Duration::seconds(secs);
    }

    pub fn set(&self, ts: Timestamp) {
        let mut guard = self.current.lock().expect("fake clock poisoned");
        *guard = ts;
    }
}

impl Clock for FakeClock {
    fn now_utc(&self) -> Timestamp {
        *self.current.lock().expect("fake clock poisoned")
    }
}
