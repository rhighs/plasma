//! The transcript scroll position for the fullscreen view.
//!
//! The offset counts rendered rows above the newest one. Zero follows the
//! tail; anything else pins the rows in view while new output grows below.

/// How far the transcript is scrolled away from its newest row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TranscriptScroll {
    offset: usize,
    total: usize,
    /// The largest offset that still fills the view.
    max: usize,
}

impl TranscriptScroll {
    /// Rows between the bottom of the view and the newest row.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Whether the view follows the newest output.
    pub fn following(&self) -> bool {
        self.offset == 0
    }

    /// Move by `delta` rows; negative moves toward older output.
    pub fn scroll(&mut self, delta: isize) {
        self.offset = self.offset.saturating_add_signed(-delta).min(self.max);
    }

    /// Return to the newest output.
    pub fn follow(&mut self) {
        self.offset = 0;
    }

    /// Scroll so `row`, counted from the top of the transcript, is the first
    /// row in view, as far as the rendered height allows.
    pub fn jump_to(&mut self, row: usize) {
        self.offset = self.max.saturating_sub(row);
    }

    /// Record the rendered height and the rows the view shows. While scrolled
    /// up, rows added below keep the same rows in view instead of pushing
    /// them away.
    pub fn measure(&mut self, total: usize, rows: usize) {
        if self.offset > 0 && total > self.total {
            self.offset = self.offset.saturating_add(total - self.total);
        }
        self.total = total;
        self.max = total.saturating_sub(rows);
        self.offset = self.offset.min(self.max);
    }

    pub fn at_top(&self) -> bool {
        self.offset == self.max
    }

    pub fn measure_prepend(&mut self, total: usize, rows: usize) {
        self.total = total;
        self.max = total.saturating_sub(rows);
        self.offset = self.offset.min(self.max);
    }

    /// Forget the position, for a session switch.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
