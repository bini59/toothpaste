use std::fmt;

/// Opaque, copyable token minted by [`RequestSeq`] or [`RequestSlot`].
///
/// The underlying sequence number is private so callers cannot forge,
/// compare ordinally, or manually increment tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestToken(u64);

impl fmt::Display for RequestToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Monotonic async request sequence guard without attached in-flight metadata.
///
/// Use [`RequestSlot`] when an in-flight request also owns progress/busy state
/// or metadata that must be cleared atomically on invalidation or completion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestSeq {
    seq: u64,
}

impl RequestSeq {
    pub const fn new() -> Self {
        Self { seq: 0 }
    }

    /// Start a new request generation and mint its [`RequestToken`].
    pub fn begin(&mut self) -> RequestToken {
        self.seq = self.seq.wrapping_add(1);
        RequestToken(self.seq)
    }

    /// Invalidate any in-flight request without minting a new token.
    pub fn invalidate(&mut self) {
        self.seq = self.seq.wrapping_add(1);
    }

    /// Alias for [`Self::invalidate`] for state-reset call sites.
    pub fn reset(&mut self) {
        self.invalidate();
    }

    /// Read the active generation token without advancing it (e.g. for a
    /// long-lived session epoch shared by multiple requests).
    pub const fn current(&self) -> RequestToken {
        RequestToken(self.seq)
    }

    /// Returns `true` iff `token` matches the active generation.
    pub const fn is_current(&self, token: RequestToken) -> bool {
        self.seq == token.0
    }
}

/// Async request slot binding a monotonic sequence to in-flight state/metadata.
///
/// - [`begin_with`](Self::begin_with) / [`begin`](Self::begin) atomically
///   advances the sequence, stores the in-flight metadata, and returns an
///   opaque [`RequestToken`].
/// - [`invalidate`](Self::invalidate) / [`reset`](Self::reset) atomically
///   advances the sequence and clears the in-flight metadata without returning
///   a token.
/// - [`is_current`](Self::is_current) and [`finish`](Self::finish) only accept
///   the currently active in-flight token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSlot<T = ()> {
    seq: RequestSeq,
    in_flight: Option<T>,
}

impl<T> Default for RequestSlot<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> RequestSlot<T> {
    pub const fn new() -> Self {
        Self {
            seq: RequestSeq::new(),
            in_flight: None,
        }
    }

    /// Atomically invalidate any previous request, record `meta` as in-flight,
    /// and return the new [`RequestToken`].
    pub fn begin_with(&mut self, meta: T) -> RequestToken {
        let token = self.seq.begin();
        self.in_flight = Some(meta);
        token
    }

    /// Atomically invalidate any in-flight request and clear its metadata.
    pub fn invalidate(&mut self) {
        self.seq.invalidate();
        self.in_flight = None;
    }

    /// Alias for [`Self::invalidate`].
    pub fn reset(&mut self) {
        self.invalidate();
    }

    /// Returns `true` iff a request is currently in-flight and matches `token`.
    pub const fn is_current(&self, token: RequestToken) -> bool {
        self.in_flight.is_some() && self.seq.is_current(token)
    }

    /// Complete the request if `token` is still current, clearing and returning
    /// its in-flight metadata. Stale or duplicate tokens return `None` without
    /// modifying the slot.
    pub fn finish(&mut self, token: RequestToken) -> Option<T> {
        if self.seq.is_current(token) {
            self.in_flight.take()
        } else {
            None
        }
    }

    /// Returns `true` while a request is in flight.
    pub const fn is_in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Borrow the active in-flight metadata, if any.
    pub const fn in_flight(&self) -> Option<&T> {
        self.in_flight.as_ref()
    }

    /// Mutably borrow the active in-flight metadata, if any.
    pub fn in_flight_mut(&mut self) -> Option<&mut T> {
        self.in_flight.as_mut()
    }
}

impl RequestSlot<()> {
    /// Atomically start a new in-flight request without custom metadata.
    pub fn begin(&mut self) -> RequestToken {
        self.begin_with(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_seq_begin_invalidate_and_is_current() {
        let mut seq = RequestSeq::new();
        let initial = seq.current();
        assert!(seq.is_current(initial));

        let t1 = seq.begin();
        assert_ne!(t1, initial);
        assert!(!seq.is_current(initial));
        assert!(seq.is_current(t1));

        let t2 = seq.begin();
        assert_ne!(t1, t2);
        assert!(!seq.is_current(t1));
        assert!(seq.is_current(t2));

        seq.invalidate();
        assert!(!seq.is_current(t2));
    }

    #[test]
    fn request_slot_begin_finish_and_duplicate_rejection() {
        let mut slot = RequestSlot::new();
        assert!(!slot.is_in_flight());

        let t1 = slot.begin_with("first");
        assert!(slot.is_in_flight());
        assert_eq!(slot.in_flight(), Some(&"first"));
        assert!(slot.is_current(t1));

        let finished = slot.finish(t1);
        assert_eq!(finished, Some("first"));
        assert!(!slot.is_in_flight());
        assert!(!slot.is_current(t1));
        // Duplicate completion for the same token is rejected.
        assert_eq!(slot.finish(t1), None);
    }

    #[test]
    fn request_slot_invalidate_clears_metadata_and_rejects_token() {
        let mut slot = RequestSlot::new();
        let t1 = slot.begin_with(true);
        assert!(slot.is_current(t1));
        assert_eq!(slot.in_flight(), Some(&true));

        slot.invalidate();
        assert!(!slot.is_in_flight());
        assert_eq!(slot.in_flight(), None);
        assert!(!slot.is_current(t1));
        assert_eq!(slot.finish(t1), None);
    }

    #[test]
    fn request_slot_overlapping_begin_replaces_metadata_and_rejects_stale() {
        let mut slot = RequestSlot::new();
        let t1 = slot.begin_with("save");
        let t2 = slot.begin_with("manual");

        assert_ne!(t1, t2);
        assert!(!slot.is_current(t1));
        assert!(slot.is_current(t2));
        assert_eq!(slot.in_flight(), Some(&"manual"));

        // Stale finish must not clear the newer request.
        assert_eq!(slot.finish(t1), None);
        assert!(slot.is_in_flight());
        assert_eq!(slot.in_flight(), Some(&"manual"));

        assert_eq!(slot.finish(t2), Some("manual"));
        assert!(!slot.is_in_flight());
    }
}
