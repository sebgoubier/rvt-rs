//! The viewer's last try at a face the exact readers refuse.
//!
//! The exporter joins two edges of a trim loop only where their saved ends are one point
//! to a hundredth of a millimetre, and refuses the face otherwise: right for a body that
//! is measured. Refused on the viewer's route, one such face in a tap or a lamp leaves
//! the whole element drawn as its box. Most of the gaps are of 0.0001 to 0.3 mm, which no
//! screen shows. Here a loop is closed across them ([`closed_ring`]) and points of its
//! rings that differ by rounding are made one ([`merge_close_parameters`]).
//!
//! This is asked only after a face was refused at the viewer's density and at the
//! exporter's, so no face drawn before is drawn otherwise, and never by an export.

use anyhow::{Result, bail};

/// The gaps (feet) a loop is closed across, tried from the smallest: 0.3 mm at most.
pub(crate) const JOINS: [f64; 5] = [1e-7, 1e-6, 1e-5, 1e-4, 1e-3];
/// The largest step in the parameters, over their range, between two ends that meet in
/// space and are taken for one.
const SAME_PARAMETER: f64 = 1e-2;
/// Parameters closer than this share of their range are one.
const MERGED: f64 = 1e-6;

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    crate::vector_math::distance(a, b)
}

/// The edges `segments` of one loop as a closed ring of parameters, its first point not
/// repeated: each edge taken from the end nearest in space to where the ring stands.
/// `range` is the parameters' extent. Two ends that meet in space but not in the
/// parameters are both kept where the surface is one point between them (a pole, a side
/// that collapses); anywhere else (a seam) the loop is refused.
pub(crate) fn closed_ring(
    at: &dyn Fn([f64; 2]) -> Result<[f64; 3]>,
    segments: &[Vec<[f64; 2]>],
    range: [f64; 2],
) -> Result<Vec<[f64; 2]>> {
    for join in JOINS {
        for reverse in [false, true] {
            if let Some(ring) = chained(at, segments, range, join, reverse)? {
                return Ok(ring);
            }
        }
    }
    bail!("a trim loop does not close within the viewer's bound")
}

/// How a ring goes on from its last point `p` to `q`, a point met in space.
enum Step {
    Same,
    Along,
    Jump,
}

fn chained(
    at: &dyn Fn([f64; 2]) -> Result<[f64; 3]>,
    segments: &[Vec<[f64; 2]>],
    range: [f64; 2],
    join: f64,
    reverse: bool,
) -> Result<Option<Vec<[f64; 2]>>> {
    let step = |p: [f64; 2], q: [f64; 2]| -> Result<Step> {
        if (0..2).all(|k| (p[k] - q[k]).abs() <= SAME_PARAMETER * range[k].abs()) {
            return Ok(Step::Same);
        }
        let here = at(p)?;
        for t in [0.25, 0.5, 0.75] {
            let between = std::array::from_fn(|k| p[k] + t * (q[k] - p[k]));
            if distance(at(between)?, here) > join.max(1e-6) {
                return Ok(Step::Jump);
            }
        }
        Ok(Step::Along)
    };
    let Some((first, rest)) = segments.split_first() else {
        return Ok(None);
    };
    let mut ring = first.clone();
    if reverse {
        ring.reverse();
    }
    for segment in rest {
        let (Some(&last), Some(&a), Some(&b)) = (ring.last(), segment.first(), segment.last())
        else {
            return Ok(None);
        };
        let here = at(last)?;
        let (da, db) = (distance(here, at(a)?), distance(here, at(b)?));
        // Both ends meet the ring on an edge around a pole, or a closed one: the
        // parameters then say which end is next.
        let apart = |q: [f64; 2]| {
            (0..2)
                .map(|k| (last[k] - q[k]).abs() / range[k].abs().max(1e-12))
                .fold(0., f64::max)
        };
        let forward = if da <= join && db <= join {
            apart(a) <= apart(b)
        } else {
            da <= db
        };
        let (near, gap) = if forward { (a, da) } else { (b, db) };
        if gap > join {
            return Ok(None);
        }
        let skip = match step(last, near)? {
            Step::Same => 1,
            Step::Along => 0,
            Step::Jump => return Ok(None),
        };
        if forward {
            ring.extend(segment.iter().skip(skip));
        } else {
            ring.extend(segment.iter().rev().skip(skip));
        }
    }
    let (Some(&first), Some(&last)) = (ring.first(), ring.last()) else {
        return Ok(None);
    };
    if distance(at(first)?, at(last)?) > join {
        return Ok(None);
    }
    match step(last, first)? {
        Step::Same => {
            ring.pop();
        }
        Step::Along => {}
        Step::Jump => return Ok(None),
    }
    Ok((ring.len() >= 3).then_some(ring))
}

/// Give one value to the parameters of `rings` that differ by rounding, on each axis, and
/// drop the points that repeat the one before. A ring left with fewer than three is
/// dropped, but for the first, the face's outline, where it is an error.
pub(crate) fn merge_close_parameters(
    mut rings: Vec<Vec<[f64; 2]>>,
    range: [f64; 2],
) -> Result<Vec<Vec<[f64; 2]>>> {
    for k in 0..2 {
        let near = MERGED * range[k].abs();
        let mut values: Vec<f64> = rings.iter().flatten().map(|p| p[k]).collect();
        values.sort_by(f64::total_cmp);
        // Each group is held to its first value, so that it cannot creep.
        values.dedup_by(|x, held| *x - *held <= near);
        for p in rings.iter_mut().flatten() {
            let i = values.partition_point(|v| *v <= p[k]);
            if i > 0 {
                p[k] = values[i - 1];
            }
        }
    }
    for ring in &mut rings {
        ring.dedup();
        while ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
    }
    if rings.first().is_none_or(|ring| ring.len() < 3) {
        bail!("degenerate boundary");
    }
    rings.retain(|ring| ring.len() >= 3);
    Ok(rings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plane whose parameters are feet.
    fn plane(p: [f64; 2]) -> Result<[f64; 3]> {
        Ok([p[0], p[1], 0.])
    }

    fn square(gap: f64) -> Vec<Vec<[f64; 2]>> {
        vec![
            vec![[0., 0.], [1., 0.]],
            // Saved the other way round, as an edge shared with a neighbour can be.
            vec![[1., 1.], [1., gap]],
            vec![[1., 1.], [0., 1.]],
            vec![[0., 1.], [0., 0.]],
        ]
    }

    #[test]
    fn a_gap_no_screen_shows_is_closed() {
        for gap in [0., 1e-8, 5e-5, 9e-4] {
            let ring = closed_ring(&plane, &square(gap), [1.; 2]).unwrap();
            assert_eq!(ring, [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]);
        }
    }

    #[test]
    fn a_missing_piece_of_edge_is_refused() {
        assert!(closed_ring(&plane, &square(2e-3), [1.; 2]).is_err());
        assert!(closed_ring(&plane, &square(0.)[..3], [1.; 2]).is_err());
    }

    /// The unit sphere, `u` round its axis and `v` its latitude.
    fn sphere(p: [f64; 2]) -> Result<[f64; 3]> {
        let ((su, cu), (sv, cv)) = (p[0].sin_cos(), p[1].sin_cos());
        Ok([cv * cu, cv * su, sv])
    }

    #[test]
    fn a_ring_runs_along_a_pole() {
        let top = std::f64::consts::FRAC_PI_2;
        let segments = vec![
            vec![[0., 0.], [1., 0.]],
            vec![[1., 0.], [1., top]],
            vec![[0., top], [0., 0.]],
        ];
        let ring = closed_ring(&sphere, &segments, [1., top]).unwrap();
        assert_eq!(ring, [[0., 0.], [1., 0.], [1., top], [0., top]]);
    }

    #[test]
    fn a_ring_does_not_jump_a_seam() {
        let turn = std::f64::consts::TAU;
        // Both sides are saved at `u = 0`, one line in space with `u = TAU`.
        let segments = vec![
            vec![[0., 0.], [3., 0.], [turn, 0.]],
            vec![[0., 0.], [0., 1.]],
            vec![[0., 1.], [3., 1.], [turn, 1.]],
            vec![[0., 1.], [0., 0.]],
        ];
        assert!(closed_ring(&sphere, &segments, [turn, 1.]).is_err());
    }

    #[test]
    fn rounding_leaves_one_value() {
        let e = 1e-10;
        let ring = vec![[0., 0.], [e, 0.], [1., e], [1. + e, 1.], [0., 1.], [0., e]];
        let rings = merge_close_parameters(vec![ring, vec![[0.5, 0.5]; 3]], [1.; 2]).unwrap();
        assert_eq!(rings, [[[0., 0.], [1., 0.], [1., 1.], [0., 1.]]]);
        assert!(merge_close_parameters(vec![vec![[0., 0.]; 4]], [1.; 2]).is_err());
    }
}
