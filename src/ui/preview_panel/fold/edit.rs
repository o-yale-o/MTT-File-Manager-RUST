//! Editor-facing mutation API of [`FoldModel`]. The text preview itself does
//! not edit documents; these methods are kept ready for the future editor
//! (user decision, this refactor intentionally leaves them in place).

use super::{FoldModel, FoldRange};

impl FoldModel {
    /// Whether anything is currently collapsed.
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// The collapsed range that hides `line`, if any.
    pub fn header_of(&self, line: usize) -> Option<FoldRange> {
        self.active.iter().copied().find(|r| r.header < line && line <= r.end)
    }

    /// The innermost foldable range containing `line` (its header is above the
    /// line). Used when the caret sits inside a block instead of on its `{` line.
    pub fn enclosing_header(&self, line: usize) -> Option<usize> {
        self.candidates
            .iter()
            .filter(|r| r.header < line && line <= r.end)
            .map(|r| r.header)
            .max()
    }

    /// Forget every fold and the detection cache (settings toggled, syntax
    /// changed by hand).
    pub fn clear(&mut self) {
        self.active.clear();
        self.candidates.clear();
        self.detected = None;
    }

    /// Expand the fold starting at `header`, if any.
    pub fn unfold_at(&mut self, header: usize) -> bool {
        let before = self.active.len();
        self.active.retain(|r| r.header != header);
        self.active.len() != before
    }

    /// Collapse every outermost detected range.
    pub fn fold_all(&mut self) {
        let mut active: Vec<FoldRange> = Vec::new();
        for c in &self.candidates {
            let nested = active.last().is_some_and(|outer| c.header <= outer.end);
            if !nested {
                active.push(*c);
            }
        }
        self.active = active;
    }

    pub fn unfold_all(&mut self) {
        self.active.clear();
    }

    /// Shift or drop folds after a line-level edit.
    ///
    /// `at` is the first affected line, `delta` the net line-count change
    /// (positive when lines were inserted). Ranges intersecting the edit are
    /// dropped: their boundaries no longer describe the text.
    pub fn on_line_delta(&mut self, at: usize, delta: isize) {
        if delta == 0 {
            return;
        }
        let shift = |r: &mut FoldRange| -> bool {
            if r.end < at {
                return true;
            }
            if r.header >= at {
                let h = r.header as isize + delta;
                let e = r.end as isize + delta;
                if h < 0 || e < h {
                    return false;
                }
                r.header = h as usize;
                r.end = e as usize;
                return true;
            }
            // The edit starts inside the range: its header or body changed.
            false
        };
        self.active.retain_mut(shift);
        self.candidates.retain_mut(shift);
        self.detected = None;
    }
}
