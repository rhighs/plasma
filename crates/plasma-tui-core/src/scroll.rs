#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TranscriptScroll {
    offset: usize,
    total: usize,
    max: usize,
    held: Option<usize>,
}

impl TranscriptScroll {
    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn first_row(&self) -> usize {
        self.max - self.offset
    }

    pub fn total_rows(&self) -> usize {
        self.total
    }

    pub fn following(&self) -> bool {
        self.offset == 0
    }

    pub fn scroll(&mut self, delta: isize) {
        self.offset = self.offset.saturating_add_signed(-delta).min(self.max);
    }

    pub fn follow(&mut self) {
        self.offset = 0;
        self.held = None;
    }

    pub fn jump_to(&mut self, row: usize) {
        self.offset = self.max.saturating_sub(row);
    }

    pub fn hold(&mut self, row: usize) {
        self.jump_to(row);
        self.held = Some(self.first_row());
    }

    pub fn held(&self) -> bool {
        self.held == Some(self.first_row())
    }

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

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
