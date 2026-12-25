//! Revit's `GNurbSpline`: a rational B-spline curve, saved as its degree, its
//! full knot vector and its control points with their weights. It is the profile
//! of some revolved and ruled faces, read on the viewer's route alone.

use anyhow::{Context, Result, ensure};

/// The highest degree read. The curves met are of degree 1 to 3.
const MAX_DEGREE: usize = 9;

#[derive(Debug, Clone)]
pub struct NurbsCurve {
    degree: usize,
    knots: Vec<f64>,
    /// `[w x, w y, w z, w]` of each control point.
    points: Vec<[f64; 4]>,
}

impl NurbsCurve {
    pub fn new(degree: usize, knots: Vec<f64>, control: &[([f64; 3], f64)]) -> Result<Self> {
        let n = control.len();
        ensure!(
            (1..=MAX_DEGREE).contains(&degree) && n > degree,
            "NURBS degree {degree} with {n} control points"
        );
        ensure!(
            knots.len() == n + degree + 1
                && knots.iter().all(|k| k.is_finite())
                && knots.windows(2).all(|w| w[0] <= w[1])
                && knots[degree] < knots[n],
            "invalid NURBS knots"
        );
        ensure!(
            control
                .iter()
                .all(|(p, w)| p.iter().all(|x| x.is_finite()) && w.is_finite() && *w > 0.),
            "invalid NURBS control point"
        );
        let points = control
            .iter()
            .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w])
            .collect();
        Ok(Self {
            degree,
            knots,
            points,
        })
    }

    /// The curve of a `GNurbSpline`'s saved fields.
    pub fn read(fields: &crate::graph_value::Fv) -> Result<Self> {
        let degree = fields["m_Degree"].as_u64().context("NURBS degree")?;
        let knots = fields["m_Knots"]
            .as_array()
            .context("NURBS knots")?
            .iter()
            .map(|k| k.as_f64().context("NURBS knot"))
            .collect::<Result<Vec<_>>>()?;
        let control = fields["m_ctrlPoints"]
            .as_array()
            .context("NURBS control points")?
            .iter()
            .map(|c| {
                let p = crate::native_saved_mesh::point::<3>(&c["m_Point"])?;
                Ok((p, c["m_w"].as_f64().context("NURBS weight")?))
            })
            .collect::<Result<Vec<_>>>()?;
        Self::new(usize::try_from(degree)?, knots, &control)
    }

    /// The parameters the curve is defined on.
    pub fn domain(&self) -> [f64; 2] {
        [self.knots[self.degree], self.knots[self.points.len()]]
    }

    /// The knots inside the domain at which the curve may turn a corner: those as
    /// many times repeated as its degree.
    pub fn corners(&self) -> Vec<f64> {
        let [lo, hi] = self.domain();
        let mut corners: Vec<f64> = self
            .knots
            .windows(self.degree)
            .filter(|w| w[0] == w[w.len() - 1] && w[0] > lo && w[0] < hi)
            .map(|w| w[0])
            .collect();
        corners.dedup();
        corners
    }

    /// The point at `t` and the derivative there, by de Boor's algorithm; `t` past an
    /// end of the domain takes that end.
    pub fn at(&self, t: f64) -> ([f64; 3], [f64; 3]) {
        let p = self.degree;
        let [lo, hi] = self.domain();
        let t = t.clamp(lo, hi);
        // The last span of some length that starts at or before `t`.
        let span = (self.knots.partition_point(|k| *k <= t) - 1)
            .min(self.knots.partition_point(|k| *k < hi) - 1);
        let mut d = [[0.; 4]; MAX_DEGREE + 1];
        d[..=p].copy_from_slice(&self.points[span - p..=span]);
        let mut slope = [0.; 4];
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = j + span - p;
                let (a, b) = (self.knots[i], self.knots[i + p + 1 - r]);
                if r == p {
                    // One pair is left: the curve's tangent runs along it.
                    slope = std::array::from_fn(|k| p as f64 * (d[j][k] - d[j - 1][k]) / (b - a));
                }
                let s = (t - a) / (b - a);
                d[j] = std::array::from_fn(|k| (1. - s) * d[j - 1][k] + s * d[j][k]);
            }
        }
        let w = d[p][3];
        let point: [f64; 3] = std::array::from_fn(|k| d[p][k] / w);
        let derivative = std::array::from_fn(|k| (slope[k] - slope[3] * point[k]) / w);
        (point, derivative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter of the unit circle, exact as a rational curve of degree 2.
    fn quarter() -> NurbsCurve {
        NurbsCurve::new(
            2,
            vec![0., 0., 0., 1., 1., 1.],
            &[
                ([1., 0., 5.], 1.),
                ([1., 1., 5.], std::f64::consts::FRAC_1_SQRT_2),
                ([0., 1., 5.], 1.),
            ],
        )
        .unwrap()
    }

    #[test]
    fn a_rational_arc_stays_on_its_circle() {
        let curve = quarter();
        for i in 0..=20 {
            let ([x, y, z], [dx, dy, dz]) = curve.at(f64::from(i) / 20.);
            assert!((x.hypot(y) - 1.).abs() < 1e-12 && (z - 5.).abs() < 1e-12);
            // A circle's tangent is square to its radius.
            assert!((x * dx + y * dy).abs() < 1e-12 && dz.abs() < 1e-12);
            assert!(dx.hypot(dy) > 0.5);
        }
        assert_eq!(curve.at(0.).0, [1., 0., 5.]);
        assert_eq!(curve.at(1.).0, [0., 1., 5.]);
        assert_eq!(curve.at(-3.).0, [1., 0., 5.]);
    }

    #[test]
    fn the_derivative_is_the_slope_of_the_points() {
        let curve = NurbsCurve::new(
            3,
            vec![0., 0., 0., 0., 0.4, 1.5, 1.5, 1.5, 1.5],
            &[
                ([0., 0., 0.], 1.),
                ([1., 2., 0.], 0.8),
                ([2., -1., 1.], 1.3),
                ([3., 0., 2.], 0.6),
                ([4., 1., 0.], 1.),
            ],
        )
        .unwrap();
        for t in [0.1, 0.39, 0.41, 0.9, 1.4] {
            let h = 1e-6;
            let (a, b) = (curve.at(t - h).0, curve.at(t + h).0);
            let slope = curve.at(t).1;
            for k in 0..3 {
                assert!((slope[k] - (b[k] - a[k]) / (2. * h)).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn a_polyline_names_its_corners() {
        let curve = NurbsCurve::new(
            1,
            vec![0., 0., 1., 2., 2.],
            &[([0., 0., 0.], 1.), ([1., 0., 0.], 1.), ([1., 1., 0.], 1.)],
        )
        .unwrap();
        assert_eq!(curve.corners(), [1.]);
        assert_eq!(curve.at(1.).0, [1., 0., 0.]);
        assert_eq!(curve.at(1.5).0, [1., 0.5, 0.]);
        assert!(quarter().corners().is_empty());
    }

    #[test]
    fn a_malformed_curve_is_refused() {
        let line = [([0., 0., 0.], 1.), ([1., 0., 0.], 1.)];
        assert!(NurbsCurve::new(1, vec![0., 0., 1., 1.], &line).is_ok());
        assert!(NurbsCurve::new(1, vec![0., 0., 1.], &line).is_err());
        assert!(NurbsCurve::new(1, vec![0., 1., 0., 1.], &line).is_err());
        assert!(NurbsCurve::new(2, vec![0., 0., 1., 1., 1.], &line).is_err());
        assert!(NurbsCurve::new(0, vec![0., 0., 1.], &line).is_err());
        let massless = [([0., 0., 0.], 1.), ([1., 0., 0.], 0.)];
        assert!(NurbsCurve::new(1, vec![0., 0., 1., 1.], &massless).is_err());
    }
}
