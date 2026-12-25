// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The history of the waterfall: rows of levels in dB.

/// Reduce `src` to `dst` columns, keeping the maximum of each group of bins
/// (a narrow carrier must not vanish). If `dst >= src.len()` the input is copied.
pub fn reduce_max(src: &[f32], dst: usize) -> Vec<f32> {
    if dst == 0 || src.is_empty() {
        return Vec::new();
    }
    if dst >= src.len() {
        return src.to_vec();
    }
    (0..dst)
        .map(|i| {
            let a = i * src.len() / dst;
            let b = ((i + 1) * src.len() / dst).max(a + 1);
            src[a..b]
                .iter()
                .copied()
                .filter(|v| !v.is_nan())
                .fold(f32::NEG_INFINITY, f32::max)
        })
        .collect()
}

/// The ring of rows (levels in dB). `head` is the newest row; older rows
/// follow it downwards and wrap at the end.
#[derive(Debug, Clone)]
pub struct Ring {
    width: usize,
    height: usize,
    db: Vec<f32>,
    head: usize,
}

impl Ring {
    pub fn new(width: usize, height: usize) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Ring {
            width,
            height,
            db: vec![f32::NEG_INFINITY; width * height],
            head: 0,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn head(&self) -> usize {
        self.head
    }

    /// Add a row (it must be `width` long; extra values are cut, missing ones are -inf).
    pub fn push(&mut self, row: &[f32]) {
        self.head = (self.head + self.height - 1) % self.height;
        let dst = &mut self.db[self.head * self.width..(self.head + 1) * self.width];
        for (i, d) in dst.iter_mut().enumerate() {
            *d = row.get(i).copied().unwrap_or(f32::NEG_INFINITY);
        }
    }

    /// An empty ring of `width` columns with the height and the newest row
    /// of this one (a row added to both is then at the same place in both).
    pub fn like(&self, width: usize) -> Ring {
        Ring { head: self.head, ..Ring::new(width, self.height) }
    }

    pub fn stored_row_mut(&mut self, r: usize) -> &mut [f32] {
        &mut self.db[r * self.width..(r + 1) * self.width]
    }

    /// The row in storage order `r`.
    pub fn stored_row(&self, r: usize) -> &[f32] {
        &self.db[r * self.width..(r + 1) * self.width]
    }

    /// The row `age` steps old (0 = newest).
    pub fn row_by_age(&self, age: usize) -> &[f32] {
        self.stored_row((self.head + age) % self.height)
    }

    /// Moves every row `cols` columns to the right (to the left when
    /// negative). The columns that become free are -inf.
    pub fn shift(&mut self, cols: isize) {
        let w = self.width;
        if cols == 0 {
            return;
        }
        if cols.unsigned_abs() >= w {
            self.db.fill(f32::NEG_INFINITY);
            return;
        }
        let k = cols.unsigned_abs();
        for row in self.db.chunks_exact_mut(w) {
            if cols > 0 {
                row.copy_within(..w - k, k);
                row[..k].fill(f32::NEG_INFINITY);
            } else {
                row.copy_within(k.., 0);
                row[w - k..].fill(f32::NEG_INFINITY);
            }
        }
    }

    /// Change the count of rows, keeping the newest ones.
    pub fn set_height(&mut self, height: usize) {
        let height = height.max(1);
        if height == self.height {
            return;
        }
        let mut n = Ring::new(self.width, height);
        for age in 0..height.min(self.height) {
            n.db[age * self.width..(age + 1) * self.width].copy_from_slice(self.row_by_age(age));
        }
        *self = n;
    }
}
