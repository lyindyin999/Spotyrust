//! Analysis-only stereo centre extraction. Pack mid and side in a single
//! complex transform. No resynthesis, heap allocation or locks in the callback.
const N: usize = 256;
type Pair = [f32; 2];

pub(super) struct Plan {
    roots: [Pair; N / 2],
    window: [f32; N],
    stride: usize,
    first: usize,
    last: usize,
}

impl Plan {
    pub(super) fn new(rate: u32) -> Self {
        let stride = ((rate as usize + 6000) / 12000).max(1);
        let hz = rate.max(1) as f32 / stride as f32 / N as f32;
        let phase = |i: usize| std::f32::consts::TAU * i as f32 / N as f32;
        Self {
            stride,
            first: ((220. / hz).ceil() as usize).max(1),
            last: ((3900. / hz) as usize).min(N / 2 - 1),
            roots: std::array::from_fn(|i| [phase(i).cos(), -phase(i).sin()]),
            window: std::array::from_fn(|i| 0.5 - 0.5 * phase(i).cos()),
        }
    }

    fn transform(&self, data: &mut [Pair; N]) {
        let mut size = 2;
        while size <= N {
            let half = size / 2;
            for part in data.chunks_exact_mut(size) {
                for j in 0..half {
                    let [re, im] = self.roots[j * (N / size)];
                    let [x, y] = part[j + half];
                    let (u, v) = (x * re - y * im, x * im + y * re);
                    let [a, b] = part[j];
                    part[j] = [a + u, b + v];
                    part[j + half] = [a - u, b - v];
                }
            }
            size *= 2;
        }
    }
}

pub(super) struct Focus {
    ring: [Pair; N],
    cursor: usize,
    sum: Pair,
    samples: usize,
}

impl Default for Focus {
    fn default() -> Self {
        Self { ring: [[0.; 2]; N], cursor: 0, sum: [0.; 2], samples: 0 }
    }
}

impl Focus {
    #[inline]
    pub(super) fn push(&mut self, plan: &Plan, left: f32, right: f32) {
        let clean = |x: f32| if x.is_finite() { x.clamp(-2., 2.) } else { 0. };
        self.sum[0] += clean(left);
        self.sum[1] += clean(right);
        self.samples += 1;
        if self.samples < plan.stride { return; }
        let [l, r] = self.sum;
        let scale = 0.5 / self.samples as f32;
        self.ring[self.cursor] = [(l + r) * scale, (l - r) * scale];
        self.cursor = (self.cursor + 1) % N;
        self.samples = 0;
        self.sum = [0.; 2];
    }

    pub(super) fn power(&self, plan: &Plan) -> f32 {
        let mut bins = [[0.; 2]; N];
        for i in 0..N {
            let [m, s] = self.ring[(self.cursor + i) % N];
            let j = (i as u8).reverse_bits() as usize;
            bins[j] = [m * plan.window[i], s * plan.window[i]];
        }
        plan.transform(&mut bins);
        let mut power = 0.;
        for k in plan.first..=plan.last {
            let [a, b] = bins[k];
            let [c, d] = bins[N - k];
            let mid = (a + c).powi(2) + (b - d).powi(2);
            let side = (a - c).powi(2) + (b + d).powi(2);
            // Equal mid/side energy means a one-sided source. Retain
            // energy shared by both channels, independently per frequency.
            let common = (mid - side).max(0.);
            power += common * common / (mid + side + 1e-12);
        }
        power / (0.75 * (N * N) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_mask_preserves_center_and_rejects_side_energy() {
        for rate in [44100, 48000, 96000] {
            let plan = Plan::new(rate);
            let mut center = Focus::default();
            let mut side = Focus::default();
            let mut combined = Focus::default();
            for i in 0..rate / 10 {
                let t = i as f32 * std::f32::consts::TAU / rate as f32;
                let x = 0.15 * (800. * t).sin();
                let y = 0.4 * (2100. * t).sin();
                center.push(&plan, x, x);
                side.push(&plan, y, 0.);
                combined.push(&plan, x + y, x);
            }
            let reference = center.power(&plan);
            assert!(reference > 0.005);
            assert!(side.power(&plan) < reference * 0.001);
            assert!((combined.power(&plan) / reference - 1.).abs() < 0.05);
        }
    }
}
