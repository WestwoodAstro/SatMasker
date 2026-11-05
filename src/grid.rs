//! A minimal row-major 2-D grid used for images, probability maps and masks.

#[derive(Clone, Debug)]
pub struct Grid<T> {
    pub w: usize,
    pub h: usize,
    pub data: Vec<T>,
}

impl<T: Clone> Grid<T> {
    pub fn new(w: usize, h: usize, fill: T) -> Self {
        Grid { w, h, data: vec![fill; w * h] }
    }
}

impl<T> Grid<T> {
    pub fn from_vec(w: usize, h: usize, data: Vec<T>) -> Self {
        assert_eq!(data.len(), w * h, "grid size mismatch");
        Grid { w, h, data }
    }

    #[inline]
    pub fn idx(&self, y: usize, x: usize) -> usize {
        y * self.w + x
    }

    #[inline]
    pub fn get(&self, y: usize, x: usize) -> &T {
        &self.data[y * self.w + x]
    }

    #[inline]
    pub fn set(&mut self, y: usize, x: usize, v: T) {
        let i = y * self.w + x;
        self.data[i] = v;
    }

    pub fn row(&self, y: usize) -> &[T] {
        &self.data[y * self.w..(y + 1) * self.w]
    }
}

pub type Mask = Grid<bool>;
pub type Image = Grid<f32>;

impl Mask {
    pub fn count(&self) -> usize {
        self.data.iter().filter(|&&v| v).count()
    }

    pub fn any(&self) -> bool {
        self.data.iter().any(|&v| v)
    }

    pub fn or_assign(&mut self, other: &Mask) {
        for (a, &b) in self.data.iter_mut().zip(&other.data) {
            *a |= b;
        }
    }
}

impl Image {
    /// Pixels at or above `t` (NaN never counts).
    pub fn threshold(&self, t: f32) -> Mask {
        use rayon::prelude::*;
        Grid { w: self.w, h: self.h, data: self.data.par_iter().map(|&v| v >= t).collect() }
    }
}
