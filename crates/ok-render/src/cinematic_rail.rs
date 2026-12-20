//! OpenKeeper's Cinematic uses jME MotionPath: noncyclic Catmull–Rom,
//! tension 0.5, with time distributed across segments by curve length.
type V = [f32; 3];

#[derive(Default)]
pub(crate) struct Rail {
    positions: Vec<V>,
    // End distance of each segment. Compute once at load, never in the frame loop.
    ends: Vec<f32>,
}

impl Rail {
    pub fn new(positions: Vec<V>) -> Self {
        let mut rail = Self { positions, ends: Vec::new() };
        let mut end = 0.;
        for i in 0..rail.positions.len().saturating_sub(1) {
            let controls = rail.controls(i);
            end += length(&controls, 0., 1., controls[1], controls[2], 0);
            rail.ends.push(end);
        }
        rail
    }

    fn controls(&self, i: usize) -> [V; 4] {
        let p = &self.positions;
        let a = p[i];
        let b = p[i + 1];
        let before = i.checked_sub(1).map_or_else(|| extrapolate(a, b), |j| p[j]);
        let after = p.get(i + 2).copied().unwrap_or_else(|| extrapolate(b, a));
        [before, a, b, after]
    }

    /// The caller restores the player camera at the end rather than looping.
    /// Keep the first pose finite even on DK2 rails with duplicate first keys.
    pub fn sample(&self, elapsed: f32, duration: f32) -> (V, usize, f32) {
        let first = self.positions.first().copied().unwrap_or([0.; 3]);
        let Some(&total) = self.ends.last() else { return (first, 0, 0.) };
        if elapsed <= 0. || total <= 0. { return (first, 0, 0.); }
        let last = self.ends.len() - 1;
        if elapsed >= duration { return (self.positions[last + 1], last, 1.); }
        let distance = elapsed * (total / duration);
        let i = self.ends.partition_point(|&end| end < distance).min(last);
        let start = i.checked_sub(1).map_or(0., |j| self.ends[j]);
        let span = self.ends[i] - start;
        let t = if span > 0. { ((distance - start) / span).clamp(0., 1.) } else { 0. };
        (catmull(&self.controls(i), t), i, t)
    }
}

fn extrapolate(a: V, b: V) -> V { std::array::from_fn(|k| a[k] + (a[k] - b[k])) }

fn catmull([a,b,c,d]: &[V; 4], t: f32) -> V {
    std::array::from_fn(|i| {
        let linear = -0.5 * a[i] + 0.5 * c[i];
        let quadratic = a[i] - 2.5 * b[i] + 2.0 * c[i] - 0.5 * d[i];
        let cubic = -0.5 * a[i] + 1.5 * b[i] - 1.5 * c[i] + 0.5 * d[i];
        ((cubic * t + quadratic) * t + linear) * t + b[i]
    })
}

fn distance(a: V, b: V) -> f32 {
    let [x,y,z] = std::array::from_fn(|i| a[i] - b[i]);
    (x*x + y*y + z*z).sqrt()
}

/// jME FastMath's adaptive midpoint length (0.001 game units).
fn length(p: &[V; 4], a: f32, b: f32, pa: V, pb: V, depth: u8) -> f32 {
    let mid = (a+b)*0.5;
    let m = catmull(p, mid);
    let sum = distance(pa,m) + distance(m,pb);
    if depth < 16 && sum > distance(pa,pb) + 0.001 {
        length(p,a,mid,pa,m,depth+1) + length(p,mid,b,m,pb,depth+1)
    } else { sum }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uneven_straight_rail_uses_distance_not_key_index() {
        let r = Rail::new(vec![[0.,0.,0.], [2.,0.,0.], [6.,0.,0.]]);
        let (v,i,t) = r.sample(5.,10.);
        assert_eq!(i, 1);
        assert!((t - 0.25).abs() < 1e-6);
        assert!((v[0] - 2.859375).abs() < 1e-6);
    }
    #[test]
    fn curved_sweep_matches_jme_motion_path_fixture() {
        // jme3-core 3.9.0-stable: getWayPointIndexForDistance + Spline.interpolate.
        let rail = Rail::new(vec![[3.,1.,-2.], [4.,2.,-2.], [4.,4.,1.], [-3.,8.,4.]]);
        let (pos, segment, t) = rail.sample(0.47, 1.0);
        assert_eq!(segment, 2);
        assert!((t - 0.140276).abs() < 1e-5);
        assert!(distance(pos, [3.3809533, 4.4574223, 1.420828]) < 1e-5);
    }
    #[test]
    fn repeated_first_key_and_stationary_rail_stay_finite() {
        let a=[1.,3.,2.]; let b=[4.,4.,0.];
        let r=Rail::new(vec![a,a,b]);
        assert_eq!(r.sample(0.,1.), (a,0,0.));
        assert_eq!(r.sample(1.,1.), (b,1,1.));
        assert_eq!(Rail::new(vec![a,a]).sample(0.5,1.),(a,0,0.));
        assert_eq!(Rail::new(vec![a]).sample(0.5,1.),(a,0,0.));
    }
}
