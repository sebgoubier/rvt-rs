//! How finely the viewer's route draws a curved face.
//!
//! The exporter's meshes are held to 0.001 ft (0.3 mm) whatever the size of the
//! face, take a row of cells a foot along straight generators, and a whole column of
//! cells at every point of the face's trim: right for a file that is measured, and
//! ten times what a screen shows. On the viewer's route
//! ([`crate::native_parametric_mesh::with_viewer_route`]) the bound follows the
//! radius ([`viewer_chord`]), a step is only put where the saved samples leave a gap
//! wider than it ([`fill_gaps`]), and the vertices inside a face that its shape does
//! not need are taken out ([`thin_interior`]). A face's border is never thinned, so the
//! points it shares with its neighbours stay shared. Two curved faces that each step
//! between the saved samples of one edge may part there, by a chord error at most. Off
//! that route nothing here is called.
use std::collections::HashMap;

/// The exporter's chord error (feet), and the finest the viewer asks.
const FINEST_CHORD: f64 = 0.001;
/// The coarsest chord error (feet, 3 mm) the viewer draws an arc with.
const COARSEST_CHORD: f64 = 0.01;
/// The chord error of a circle in 24 segments, as a share of its radius: `1 - cos(pi / 24)`.
const CHORD_PER_RADIUS: f64 = 0.008_555;
/// How far (feet, 1.5 mm) the surface's own vertices may lie from the thinned mesh.
const THINNING_ERROR: f64 = 0.005;
/// The most (cosine of 25 degrees) the normal may turn across a triangle the thinning
/// makes, unless it turned more there already.
const THINNING_TURN: f64 = 0.906_307_787;
/// A move of the surface (feet) small enough to take without looking for a smaller one.
const GOOD_ENOUGH: f64 = 0.001;
/// A vertex taken out this near (feet) to its triangle needs no more looking after: the
/// distance to a triangle is convex, so the corners round it answer for it.
const ON_TRIANGLE: f64 = 1e-6;
/// The most neighbours of a vertex the thinning looks at.
const MAX_VALENCE: usize = 24;
/// The most vertices taken out one after another that one triangle answers for.
const MAX_HELD: usize = 48;
/// The most passes over a face's vertices.
const MAX_PASSES: usize = 12;

/// How far (feet) a segment of an arc between a curved face and a plane may leave it
/// on the viewer's route.
pub(crate) const VIEWER_EDGE_SAGITTA: f64 = 0.001;

/// The chord error (feet) the viewer draws an arc of `radius` with: 24 segments a
/// turn, between the exporter's own bound and 3 mm.
pub(crate) fn viewer_chord(radius: f64) -> f64 {
    let chord = radius * CHORD_PER_RADIUS;
    if chord.is_finite() {
        chord.clamp(FINEST_CHORD, COARSEST_CHORD)
    } else {
        FINEST_CHORD
    }
}

/// `min`, `max` and the `knots` between them, sorted, each gap wider than `step` cut
/// in equal parts no wider than it. `None` where that takes more than `limit` values.
pub(crate) fn fill_gaps(
    min: f64,
    max: f64,
    step: f64,
    knots: impl Iterator<Item = f64>,
    limit: usize,
) -> Option<Vec<f64>> {
    let mut held: Vec<f64> = knots
        .filter(|v| v.is_finite() && *v > min && *v < max)
        .collect();
    held.push(min);
    held.push(max);
    held.sort_by(f64::total_cmp);
    held.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);
    // The range's own ends, not a knot within the rounding of one.
    if let Some(last) = held.last_mut() {
        *last = max;
    }
    let mut out = vec![*held.first()?];
    for gap in held.windows(2) {
        let parts = ((gap[1] - gap[0]) / step - 1e-9).ceil().max(1.);
        if !parts.is_finite() || parts + out.len() as f64 > limit as f64 {
            return None;
        }
        let count = parts as usize;
        out.extend((1..count).map(|i| gap[0] + (gap[1] - gap[0]) * i as f64 / parts));
        out.push(gap[1]);
    }
    Some(out)
}

type P3 = [f64; 3];

fn sub(a: P3, b: P3) -> P3 {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The weights of the point of triangle `a b c` nearest to `p`, and its squared distance.
fn nearest(p: P3, [a, b, c]: [P3; 3]) -> ([f64; 3], f64) {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let weights = (|| {
        let (d1, d2) = (dot(ab, ap), dot(ac, ap));
        if d1 <= 0. && d2 <= 0. {
            return [1., 0., 0.];
        }
        let bp = sub(p, b);
        let (d3, d4) = (dot(ab, bp), dot(ac, bp));
        if d3 >= 0. && d4 <= d3 {
            return [0., 1., 0.];
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0. && d1 >= 0. && d3 <= 0. {
            let t = d1 / (d1 - d3);
            return [1. - t, t, 0.];
        }
        let cp = sub(p, c);
        let (d5, d6) = (dot(ab, cp), dot(ac, cp));
        if d6 >= 0. && d5 <= d6 {
            return [0., 0., 1.];
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0. && d2 >= 0. && d6 <= 0. {
            let t = d2 / (d2 - d6);
            return [1. - t, 0., t];
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0. && d4 - d3 >= 0. && d5 - d6 >= 0. {
            let t = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            return [0., 1. - t, t];
        }
        let sum = va + vb + vc;
        [va / sum, vb / sum, vc / sum]
    })();
    let q: P3 = std::array::from_fn(|k| weights[0] * a[k] + weights[1] * b[k] + weights[2] * c[k]);
    let away = sub(p, q);
    (weights, dot(away, away))
}

/// A face's mesh while its interior is thinned.
struct Thinning {
    at: Vec<P3>,
    normal: Vec<P3>,
    /// A triangle taken out holds `u32::MAX` three times.
    triangles: Vec<[u32; 3]>,
    /// The triangles each vertex is a corner of, taken-out ones among them.
    around: Vec<Vec<u32>>,
    /// The vertices taken out that each triangle now stands for.
    held: Vec<Vec<u32>>,
    /// Whether the triangles round a vertex changed since it was last looked at.
    stirred: Vec<bool>,
}

/// What the triangles round a vertex ask of those that replace them.
struct Limits {
    /// The way they face together, of unit length.
    facing: P3,
    /// The least cosine between two corner normals of one.
    turned: f64,
}

/// What putting a vertex on a neighbour makes: its triangles, and the vertices each holds.
struct Collapse {
    worst: f64,
    triangles: Vec<([u32; 3], Vec<u32>)>,
}

impl Thinning {
    fn corners(&self, t: [u32; 3]) -> [P3; 3] {
        t.map(|i| self.at[i as usize])
    }

    /// The least cosine between two corner normals of a triangle.
    fn turn(&self, t: [u32; 3]) -> f64 {
        let [a, b, c] = t.map(|i| self.normal[i as usize]);
        dot(a, b).min(dot(b, c)).min(dot(c, a))
    }

    /// The neighbours of `v` in the order they go round it, and the triangles between
    /// them; `None` unless they close one ring.
    fn ring(&mut self, v: u32) -> Option<(Vec<u32>, Vec<u32>)> {
        let triangles = &self.triangles;
        self.around[v as usize].retain(|&t| triangles[t as usize].contains(&v));
        let star = self.around[v as usize].clone();
        if !(3..=MAX_VALENCE).contains(&star.len()) {
            return None;
        }
        let links: Vec<(u32, u32)> = star
            .iter()
            .map(|&t| {
                let t = self.triangles[t as usize];
                let i = t.iter().position(|&x| x == v).unwrap_or(0);
                (t[(i + 1) % 3], t[(i + 2) % 3])
            })
            .collect();
        let mut ring = vec![links[0].0];
        let mut next = links[0].1;
        while next != links[0].0 {
            if ring.contains(&next) || ring.len() >= links.len() {
                return None;
            }
            ring.push(next);
            next = links.iter().find(|l| l.0 == next)?.1;
        }
        (ring.len() == links.len()).then_some((ring, star))
    }

    fn limits(&self, star: &[u32]) -> Limits {
        let mut facing = [0.; 3];
        let mut turned = THINNING_TURN;
        for &t in star {
            let t = self.triangles[t as usize];
            let [a, b, c] = self.corners(t);
            let area = cross(sub(b, a), sub(c, a));
            facing = std::array::from_fn(|k| facing[k] + area[k]);
            turned = turned.min(self.turn(t));
        }
        let length = dot(facing, facing).sqrt();
        Limits {
            facing: facing.map(|x| x / length),
            turned,
        }
    }

    /// `v`, ringed by `ring`, put on its neighbour `ring[k]`; `None` where that tears,
    /// folds or bends the mesh past the bounds, or moves it by more than `bound` (squared).
    fn collapse(
        &self,
        v: u32,
        ring: &[u32],
        star: &[u32],
        k: usize,
        limits: &Limits,
        bound: f64,
    ) -> Option<Collapse> {
        let n = ring.len();
        let onto = ring[k];
        // An edge from `onto` to a farther vertex of the ring would be made twice.
        for &t in &self.around[onto as usize] {
            let t = self.triangles[t as usize];
            if !t.contains(&onto) || t.contains(&v) {
                continue;
            }
            for x in t {
                if x != onto
                    && x != ring[(k + 1) % n]
                    && x != ring[(k + n - 1) % n]
                    && ring.contains(&x)
                {
                    return None;
                }
            }
        }
        let mut made = Vec::with_capacity(n - 2);
        for i in 1..n - 1 {
            let t = [onto, ring[(k + i) % n], ring[(k + i + 1) % n]];
            let [a, b, c] = self.corners(t);
            let area = cross(sub(b, a), sub(c, a));
            let length = dot(area, area).sqrt();
            // Written so that a star that faces nowhere (a NaN) is left alone.
            let faces_as_before = dot(area, limits.facing) >= 0.5 * length;
            if length <= 1e-10 || !faces_as_before || self.turn(t) < limits.turned {
                return None;
            }
            made.push((t, Vec::new()));
        }
        let mut worst = 0.0_f64;
        let held = star.iter().flat_map(|&t| &self.held[t as usize]).copied();
        for point in std::iter::once(v).chain(held) {
            let p = self.at[point as usize];
            let (best, weights, squared) = made
                .iter()
                .enumerate()
                .map(|(i, (t, _))| {
                    let (weights, squared) = nearest(p, self.corners(*t));
                    (i, weights, squared)
                })
                .min_by(|a, b| a.2.total_cmp(&b.2))?;
            if squared > bound {
                return None;
            }
            let [a, b, c] = made[best].0.map(|i| self.normal[i as usize]);
            let shaded: P3 =
                std::array::from_fn(|k| weights[0] * a[k] + weights[1] * b[k] + weights[2] * c[k]);
            let own = self.normal[point as usize];
            if dot(shaded, own) < limits.turned * dot(shaded, shaded).sqrt() {
                return None;
            }
            worst = worst.max(squared);
            if squared > ON_TRIANGLE * ON_TRIANGLE {
                made[best].1.push(point);
            }
            if made[best].1.len() > MAX_HELD {
                return None;
            }
        }
        Some(Collapse {
            worst,
            triangles: made,
        })
    }

    /// Takes `v` out, on the neighbour that moves the surface least.
    fn take_out(&mut self, v: u32) -> bool {
        let Some((ring, star)) = self.ring(v) else {
            return false;
        };
        // Nearest first; one that hardly moves the surface is taken at once.
        let from = self.at[v as usize];
        let mut order: Vec<(f64, usize)> = ring
            .iter()
            .enumerate()
            .map(|(k, &i)| {
                let away = sub(self.at[i as usize], from);
                (dot(away, away), k)
            })
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let limits = self.limits(&star);
        let mut best: Option<Collapse> = None;
        for (_, k) in order {
            let bound = best.as_ref().map_or(THINNING_ERROR.powi(2), |b| b.worst);
            if let Some(found) = self.collapse(v, &ring, &star, k, &limits, bound) {
                let close = found.worst <= GOOD_ENOUGH.powi(2);
                best = Some(found);
                if close {
                    break;
                }
            }
        }
        let Some(best) = best else {
            return false;
        };
        for &t in &star {
            self.triangles[t as usize] = [u32::MAX; 3];
            self.held[t as usize] = Vec::new();
        }
        for (&slot, (t, held)) in star.iter().zip(best.triangles) {
            self.triangles[slot as usize] = t;
            self.held[slot as usize] = held;
            for i in t {
                let around = &mut self.around[i as usize];
                if !around.contains(&slot) {
                    around.push(slot);
                }
            }
        }
        self.around[v as usize] = Vec::new();
        for i in ring {
            self.stirred[i as usize] = true;
        }
        true
    }
}

/// Takes out of one face's mesh the vertices inside it that its shape does not need:
/// each is put on a neighbour while every vertex of the mesh given stays within
/// 0.005 ft of the one drawn and the normal turns no more than 25 degrees across a
/// triangle. A vertex on the border, or where the triangles do not close round it, is
/// never taken out, so no edge shared with a neighbouring face changes. Vertices
/// that repeat a point and its normal become one. A mesh with nothing to take out is
/// left as it was.
pub(crate) fn thin_interior(
    vertices: &mut Vec<P3>,
    normals: &mut Vec<P3>,
    triangles: &mut Vec<[u32; 3]>,
) {
    if normals.len() != vertices.len()
        || triangles.len() < 4
        || vertices
            .iter()
            .chain(&*normals)
            .flatten()
            .any(|x| !x.is_finite())
    {
        return;
    }
    let mut known: HashMap<[i64; 6], u32> = HashMap::with_capacity(vertices.len());
    let (mut at, mut normal) = (Vec::new(), Vec::new());
    let welded: Vec<u32> = vertices
        .iter()
        .zip(&*normals)
        .map(|(p, n)| {
            let key = std::array::from_fn(|k| {
                if k < 3 {
                    (p[k] * 1e8).round() as i64
                } else {
                    (n[k - 3] * 1e4).round() as i64
                }
            });
            *known.entry(key).or_insert_with(|| {
                at.push(*p);
                normal.push(*n);
                (at.len() - 1) as u32
            })
        })
        .collect();
    drop(known);
    let kept: Vec<[u32; 3]> = triangles
        .iter()
        .map(|t| t.map(|i| welded[i as usize]))
        .filter(|[a, b, c]| a != b && b != c && c != a)
        .collect();
    // An edge inside the face runs once each way.
    let mut runs: HashMap<(u32, u32), [u32; 2]> = HashMap::with_capacity(kept.len() * 2);
    for &[a, b, c] in &kept {
        for (i, j) in [(a, b), (b, c), (c, a)] {
            runs.entry((i.min(j), i.max(j))).or_default()[usize::from(i > j)] += 1;
        }
    }
    let mut locked = vec![false; at.len()];
    for ((i, j), run) in runs {
        if run != [1, 1] {
            locked[i as usize] = true;
            locked[j as usize] = true;
        }
    }
    let mut around = vec![Vec::new(); at.len()];
    for (t, corners) in kept.iter().enumerate() {
        for &i in corners {
            around[i as usize].push(t as u32);
        }
    }
    let mut mesh = Thinning {
        held: vec![Vec::new(); kept.len()],
        at,
        normal,
        triangles: kept,
        around,
        stirred: vec![true; locked.len()],
    };
    let mut taken = 0;
    let mut left: Vec<u32> = (0..mesh.at.len() as u32)
        .filter(|&v| !locked[v as usize])
        .collect();
    for _ in 0..MAX_PASSES {
        let before = left.len();
        left.retain(|&v| {
            // One that could not go stays until something moves beside it.
            !std::mem::replace(&mut mesh.stirred[v as usize], false) || !mesh.take_out(v)
        });
        taken += before - left.len();
        if left.is_empty() || (before - left.len()) * 50 < before {
            break;
        }
    }
    if taken == 0 {
        return;
    }
    let mut place = vec![u32::MAX; mesh.at.len()];
    vertices.clear();
    normals.clear();
    triangles.clear();
    for t in &mesh.triangles {
        if t[0] == u32::MAX {
            continue;
        }
        triangles.push(t.map(|i| {
            let slot = &mut place[i as usize];
            if *slot == u32::MAX {
                *slot = vertices.len() as u32;
                vertices.push(mesh.at[i as usize]);
                normals.push(mesh.normal[i as usize]);
            }
            *slot
        }));
    }
    vertices.shrink_to_fit();
    normals.shrink_to_fit();
    triangles.shrink_to_fit();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter tube of radius 1, `rows` rows of `columns` cells, its rows one apart.
    fn tube(columns: usize, rows: usize) -> (Vec<P3>, Vec<P3>, Vec<[u32; 3]>) {
        let (mut vertices, mut normals, mut triangles) = (Vec::new(), Vec::new(), Vec::new());
        for j in 0..=rows {
            for i in 0..=columns {
                let (s, c) = (std::f64::consts::FRAC_PI_2 * i as f64 / columns as f64).sin_cos();
                vertices.push([c, s, j as f64]);
                normals.push([c, s, 0.]);
            }
        }
        let row = columns + 1;
        for j in 0..rows {
            for i in 0..columns {
                let [a, b, c, d] = [0, 1, row, row + 1].map(|k| (j * row + i + k) as u32);
                triangles.extend([[a, b, d], [a, d, c]]);
            }
        }
        (vertices, normals, triangles)
    }

    fn border(
        vertices: &[P3],
        triangles: &[[u32; 3]],
    ) -> std::collections::BTreeSet<[[i64; 3]; 2]> {
        let mut runs = HashMap::new();
        for &[a, b, c] in triangles {
            for (i, j) in [(a, b), (b, c), (c, a)] {
                let key = |i: u32| vertices[i as usize].map(|x| (x * 1e6).round() as i64);
                let (p, q) = (key(i), key(j));
                *runs.entry([p.min(q), p.max(q)]).or_insert(0) += 1;
            }
        }
        runs.into_iter().filter(|r| r.1 == 1).map(|r| r.0).collect()
    }

    // The bound of an arc: the exporter's on a pipe, a 24th of a turn on a column, 3 mm on a dome.
    #[test]
    fn the_chord_follows_the_radius_between_its_bounds() {
        assert_eq!(viewer_chord(0.05), 0.001);
        let segments = |r: f64| std::f64::consts::PI / (1. - viewer_chord(r) / r).acos();
        assert!((segments(0.5) - 24.).abs() < 0.1, "{}", segments(0.5));
        assert_eq!(viewer_chord(40.), 0.01);
        assert_eq!(viewer_chord(f64::NAN), 0.001);
    }

    // Saved samples closer than the step get no step of their own beside them.
    #[test]
    fn a_step_is_only_put_in_a_gap_wider_than_it() {
        let filled =
            |knots: &[f64], step| fill_gaps(0., 1., step, knots.iter().copied(), 100).unwrap();
        assert_eq!(filled(&[0.25, 0.5, 0.75], 0.3), [0., 0.25, 0.5, 0.75, 1.]);
        assert_eq!(filled(&[0.5], 0.25), [0., 0.25, 0.5, 0.75, 1.]);
        assert_eq!(filled(&[-1., 2., f64::NAN], 1e9), [0., 1.]);
        assert!(fill_gaps(0., 1., 1e-3, std::iter::empty(), 100).is_none());
    }

    // The rows along straight generators go, the border keeps every segment.
    #[test]
    fn rows_along_a_tube_are_taken_out_and_its_border_kept() {
        let (mut v, mut n, mut t) = tube(8, 40);
        let before = border(&v, &t);
        assert_eq!(t.len(), 640);
        thin_interior(&mut v, &mut n, &mut t);
        assert_eq!(border(&v, &t), before);
        // A border of 96 points with nothing inside would be 94 triangles.
        assert!(t.len() <= 100, "{}", t.len());
        assert_eq!(v.len(), n.len());
        for t in &t {
            let [a, b, c] = t.map(|i| v[i as usize]);
            let area = cross(sub(b, a), sub(c, a));
            let out: P3 = [a[0] + b[0] + c[0], a[1] + b[1] + c[1], 0.];
            assert!(dot(area, out) > 0., "a triangle is turned over");
        }
    }

    // A dome keeps the vertices its shape needs: all of its own stay within the bound.
    #[test]
    fn a_dome_keeps_its_shape() {
        let steps = 48;
        let (mut v, mut n, mut t) = (Vec::new(), Vec::new(), Vec::new());
        for j in 0..=steps {
            for i in 0..=steps {
                let [x, y] = [i, j].map(|k| k as f64 / steps as f64 - 0.5);
                let z = (4. - x * x - y * y).sqrt();
                v.push([x, y, z]);
                n.push([x / 2., y / 2., z / 2.]);
            }
        }
        for j in 0..steps {
            for i in 0..steps {
                let a = (j * (steps + 1) + i) as u32;
                let c = a + steps as u32 + 1;
                t.extend([[a, a + 1, c + 1], [a, c + 1, c]]);
            }
        }
        let (all, whole, edge) = (v.clone(), t.len(), border(&v, &t));
        thin_interior(&mut v, &mut n, &mut t);
        assert_eq!(border(&v, &t), edge);
        assert!(t.len() * 8 < whole, "{} of {whole}", t.len());
        assert!(v.len() > 4 * steps, "the dome went flat");
        for p in all {
            let away = t
                .iter()
                .map(|t| nearest(p, t.map(|i| v[i as usize])).1)
                .fold(f64::INFINITY, f64::min);
            assert!(away.sqrt() <= THINNING_ERROR + 1e-9);
        }
    }

    // Two triangles of a hole's rim and a mesh of nothing inside stay as they were.
    #[test]
    fn a_mesh_with_nothing_inside_is_left_alone() {
        let (mut v, mut n, mut t) = tube(6, 1);
        let given = (v.clone(), t.clone());
        thin_interior(&mut v, &mut n, &mut t);
        assert_eq!((v, t), given);
    }
}
