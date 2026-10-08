use std::ops::Add;
use std::ops::AddAssign;
use std::ops::Div;

use uom::num_traits;
use uom::si::f64::Ratio;
use uom::si::ratio::ratio;

use super::{byte, second, Information, Time};

/// A min function that assumes no NaNs and at least one element
pub fn min<Q: PartialOrd>(values: impl IntoIterator<Item = Q>) -> Q {
    values
        .into_iter()
        .min_by(|a, b| a.partial_cmp(b).expect("No NaN values"))
        .expect("'min' requires at least one element")
}

/// A max function that assumes no NaNs and at least one element
pub fn max<Q: PartialOrd>(values: impl IntoIterator<Item = Q>) -> Q {
    values
        .into_iter()
        .max_by(|a, b| a.partial_cmp(b).expect("No NaN values"))
        .expect("'max' requires at least one element")
}

/// A mean function that assumes at least one element
pub fn mean<Q, P>(values: impl IntoIterator<Item = Q>) -> Q
where
    Q: AddAssign + num_traits::Zero + Div<Ratio, Output = P>,
    P: Into<Q>,
{
    let mut sum = Q::zero();
    let mut count = 0;
    for value in values {
        sum += value;
        count += 1;
    }

    let count = Ratio::new::<ratio>(count as f64);
    (sum / count).into()
}

pub fn median<Q, P>(values: impl IntoIterator<Item = Q>) -> Q
where
    Q: Copy + PartialOrd + Add<Output = Q> + Div<Ratio, Output = P>,
    P: Into<Q>,
{
    let mut values = values.into_iter().collect::<Vec<_>>();
    assert!(
        !values.is_empty(),
        "median requires at least one measurement"
    );
    values.sort_by(|a, b| a.partial_cmp(b).expect("No NaN values"));

    let len = values.len();
    if len % 2 == 0 {
        let mid = len / 2;
        let a = &values[mid - 1];
        let b = &values[mid];
        ((*a + *b) / Ratio::new::<ratio>(2.)).into()
    } else {
        values[len / 2]
    }
}

/// This is just sad, but after several hours trying to figure out how to write
/// a generic `standard_deviation` function using `uom` quantities, I gave up.
pub trait UnsafeRawValue {
    fn unsafe_raw_value(&self) -> f64;
    fn unsafe_from_raw_value(value: f64) -> Self;
}

impl UnsafeRawValue for Time {
    fn unsafe_raw_value(&self) -> f64 {
        self.get::<second>()
    }

    fn unsafe_from_raw_value(value: f64) -> Self {
        Time::new::<second>(value)
    }
}

impl UnsafeRawValue for Information {
    fn unsafe_raw_value(&self) -> f64 {
        self.get::<byte>()
    }

    fn unsafe_from_raw_value(value: f64) -> Self {
        Information::new::<byte>(value)
    }
}

impl UnsafeRawValue for Ratio {
    fn unsafe_raw_value(&self) -> f64 {
        self.get::<ratio>()
    }

    fn unsafe_from_raw_value(value: f64) -> Self {
        Ratio::new::<ratio>(value)
    }
}

fn standard_deviation_f64(values: &[f64]) -> f64 {
    let mean_value = mean(values.iter().copied());

    let mut squared_deviations = 0.;
    let mut n = 0;
    for value in values {
        let deviation = value - mean_value;
        squared_deviations += deviation * deviation;
        n += 1;
    }

    (1. / ((n - 1) as f64) * squared_deviations).sqrt()
}

pub fn standard_deviation<Q: UnsafeRawValue>(values: impl IntoIterator<Item = Q> + Clone) -> Q {
    let values: Vec<_> = values.into_iter().map(|q| q.unsafe_raw_value()).collect();
    let result = standard_deviation_f64(&values);
    Q::unsafe_from_raw_value(result)
}

/// Compute modified Z-scores for a given sample. A (unmodified) Z-score is defined by
/// `(x_i - x_mean)/x_stddev` whereas the modified Z-score is defined by `(x_i - x_median)/MAD`
/// where MAD is the median absolute deviation.
///
/// References:
/// - <https://en.wikipedia.org/wiki/Median_absolute_deviation>
pub fn modified_zscores_f64(xs: &[f64]) -> Vec<f64> {
    assert!(!xs.is_empty());

    // Compute sample median:
    let x_median = median(xs.iter().copied());

    // Compute the absolute deviations from the median:
    let deviations: Vec<f64> = xs.iter().map(|x| (x - x_median).abs()).collect();

    // Compute median absolute deviation:
    let mad = median(deviations.iter().copied());

    // Handle MAD == 0 case
    let mad = if mad > 0.0 { mad } else { f64::EPSILON };

    // Compute modified Z-scores (x_i - x_median) / MAD
    xs.iter().map(|&x| (x - x_median) / mad).collect()
}

/// A sample's size, mean, and standard deviation (with Bessel's correction).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moments {
    pub count: usize,
    pub mean: f64,
    pub stddev: f64,
}

impl Moments {
    /// Compute the moments of a nonempty sample.
    pub fn of(values: &[f64]) -> Self {
        Self {
            count: values.len(),
            mean: mean(values.iter().copied()),
            stddev: if values.len() > 1 {
                standard_deviation_f64(values)
            } else {
                0.0
            },
        }
    }
}

/// The comparison of two nonnegative samples' means at the 95% confidence
/// level: the interval of their difference and Fieller's interval of their
/// ratio, which agree on significance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Comparison {
    /// The difference `mean(b) - mean(a)`.
    pub diff: f64,
    /// Half the width of the confidence interval of `diff`, which accounts
    /// for the variance of both samples. Zero if neither sample varies.
    pub half_width: f64,
    /// The degrees of freedom of both intervals, usually fractional, and
    /// infinite if neither sample varies.
    pub df: f64,
    /// The confidence interval of `mean(b) / mean(a)`, clamped at zero, or
    /// `None` if `mean(a)` isn't significantly above zero, which makes the
    /// interval unbounded.
    pub ratio: Option<(f64, f64)>,
}

impl Comparison {
    /// Whether the means differ at the 5% significance level, that is, whether
    /// the difference's interval excludes zero and the ratio's excludes one.
    /// Swapping the samples keeps this decision.
    pub fn is_significant(&self) -> bool {
        self.diff.abs() > self.half_width
    }
}

/// Compare the mean of sample `b` with that of sample `a` without assuming
/// equal variances. Returns `None` if either sample has fewer than two values,
/// because its variance is unknown.
///
/// The ratio's interval contains every `r` for which Welch's t-test doesn't
/// reject `mean(b) = r * mean(a)` (Fieller's method). Unlike the difference's
/// interval divided by `mean(a)`, it accounts for the uncertainty of the
/// divisor, which can make it asymmetric, and swapping the samples gives the
/// reciprocal interval. Both intervals use the degrees of freedom of that test
/// at the estimated ratio, so the decision at `r = 1` is the same t-test as for
/// the difference.
pub fn compare(a: Moments, b: Moments) -> Option<Comparison> {
    if a.count < 2 || b.count < 2 {
        return None;
    }

    // Estimate the variance of each mean.
    let variance_a = a.stddev * a.stddev / a.count as f64;
    let variance_b = b.stddev * b.stddev / b.count as f64;
    let diff = b.mean - a.mean;
    if variance_a + variance_b == 0.0 {
        let quotient = b.mean / a.mean;
        return Some(Comparison {
            diff,
            half_width: 0.0,
            df: f64::INFINITY,
            ratio: (a.mean > 0.0).then_some((quotient, quotient)),
        });
    }

    // Find the Welch-Satterthwaite degrees of freedom of mean(b) - r * mean(a)
    // at r = mean(b) / mean(a), from the variances weighted by mean(a)^2 so
    // that a zero mean needs no division. Both weights vanish only if one
    // sample is all zeros, and then the other sample's degrees of freedom
    // apply, as the unweighted variances give.
    let (mut weight_a, mut weight_b) = (b.mean * b.mean * variance_a, a.mean * a.mean * variance_b);
    if weight_a + weight_b == 0.0 {
        (weight_a, weight_b) = (variance_a, variance_b);
    }
    let df = (weight_a + weight_b).powi(2)
        / (weight_a * weight_a / (a.count - 1) as f64 + weight_b * weight_b / (b.count - 1) as f64);
    let t = t_quantile(0.975, df);

    // Fieller's interval is the solution of the quadratic inequality
    // (mean(b) - r * mean(a))^2 <= t^2 * (variance_b + r^2 * variance_a), which
    // is bounded if its leading coefficient is positive. The smaller root comes
    // from the product of the roots, which avoids cancellation.
    let leading = a.mean * a.mean - t * t * variance_a;
    let interval = (a.mean > 0.0 && leading > 0.0).then(|| {
        let constant = b.mean * b.mean - t * t * variance_b;
        let discriminant = t * t * (variance_b * leading + b.mean * b.mean * variance_a);
        let sum = a.mean * b.mean + discriminant.sqrt();
        // Only a sample b of zeros makes the sum zero, and then so is the ratio.
        if sum == 0.0 {
            (0.0, 0.0)
        } else {
            ((constant / sum).max(0.0), sum / leading)
        }
    });

    Some(Comparison {
        diff,
        half_width: t * (variance_a + variance_b).sqrt(),
        df,
        ratio: interval,
    })
}

/// Return the `p` quantile of Student's t distribution with `df` degrees of
/// freedom, for 0.5 < p < 1 and df >= 1, accurate to about 1e-10.
///
/// Welch's degrees of freedom are usually fractional, and the quantile changes
/// steeply between 1 and 2 (from 12.7 to 4.3 for p = 0.975), so it is computed
/// by inverting the distribution function rather than interpolating a table.
pub fn t_quantile(p: f64, df: f64) -> f64 {
    debug_assert!(p > 0.5 && p < 1.0 && df >= 1.0, "p={} df={}", p, df);
    // Beyond this, the quantile is within 1e-7 of the normal distribution's,
    // while ln_gamma loses absolute precision as its argument grows.
    let df = df.min(1e7);
    let tail = 1.0 - p;

    // Bracket the quantile, then bisect.
    let (mut low, mut high) = (0.0, 1.0);
    while t_upper_tail(high, df) > tail {
        low = high;
        high *= 2.0;
    }
    while high - low > 1e-10 {
        let middle = (low + high) / 2.0;
        if t_upper_tail(middle, df) > tail {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low + high) / 2.0
}

/// Return P(T > t) for t >= 0 under Student's t distribution.
fn t_upper_tail(t: f64, df: f64) -> f64 {
    0.5 * regularized_incomplete_beta(df / 2.0, 0.5, df / (df + t * t))
}

/// Return the regularized incomplete beta function I_x(a, b) for a, b > 0.
fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let ln_front = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (-x).ln_1p();
    let front = ln_front.exp();
    // The continued fraction converges quickly on this side of its mean, and
    // the symmetry I_x(a, b) = 1 - I_(1-x)(b, a) covers the other.
    if x < (a + 1.0) / (a + b + 2.0) {
        front * beta_continued_fraction(a, b, x) / a
    } else {
        1.0 - front * beta_continued_fraction(b, a, 1.0 - x) / b
    }
}

/// Evaluate the continued fraction of the incomplete beta function with the
/// modified Lentz method (Numerical Recipes, `betacf`).
fn beta_continued_fraction(a: f64, b: f64, x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let nonzero = |value: f64| if value.abs() < TINY { TINY } else { value };

    let mut c = 1.0;
    let mut d = 1.0 / nonzero(1.0 - (a + b) * x / (a + 1.0));
    let mut result = d;
    for m in 1..10_000 {
        let m = f64::from(m);

        // Even step.
        let numerator = m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m));
        d = 1.0 / nonzero(1.0 + numerator * d);
        c = nonzero(1.0 + numerator / c);
        result *= d * c;

        // Odd step.
        let numerator = -(a + m) * (a + b + m) * x / ((a + 2.0 * m) * (a + 2.0 * m + 1.0));
        d = 1.0 / nonzero(1.0 + numerator * d);
        c = nonzero(1.0 + numerator / c);
        let delta = d * c;
        result *= delta;
        if (delta - 1.0).abs() < 1e-15 {
            break;
        }
    }
    result
}

/// Return ln(Gamma(x)) for x >= 0.5, using the Lanczos approximation (g = 7,
/// n = 9), accurate to about 1e-15 relative to Gamma(x).
fn ln_gamma(x: f64) -> f64 {
    const COEFFICIENTS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let x = x - 1.0;
    let mut sum = COEFFICIENTS[0];
    for (index, coefficient) in COEFFICIENTS.iter().enumerate().skip(1) {
        sum += coefficient / (x + index as f64);
    }
    let t = x + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + sum.ln()
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;
    use uom::si::information::kibibyte;
    use uom::si::time::{microsecond, millisecond};

    #[test]
    fn test_min() {
        assert_eq!(1.0, min([1.0]));
        assert_eq!(-1.0, min([-1.0]));
        assert_eq!(-2.0, min([-2.0, -1.0]));
        assert_eq!(-1.0, min([-1.0, 1.0]));
        assert_eq!(-1.0, min([1.0, -1.0, 0.0]));

        let values = vec![
            Information::new::<kibibyte>(1.0),
            Information::new::<byte>(2.0),
            Information::new::<byte>(3.0),
        ];
        assert_eq!(min(&values).get::<byte>(), 2.0);
    }

    #[test]
    fn test_max() {
        assert_eq!(1.0, max([1.0]));
        assert_eq!(-1.0, max([-1.0]));
        assert_eq!(-1.0, max([-2.0, -1.0]));
        assert_eq!(1.0, max([-1.0, 1.0]));
        assert_eq!(1.0, max([-1.0, 1.0, 0.0]));

        let values = vec![
            Information::new::<byte>(1.0),
            Information::new::<kibibyte>(2.0),
            Information::new::<byte>(3.0),
        ];
        assert_eq!(max(&values).get::<kibibyte>(), 2.0);
    }

    #[test]
    fn test_mean() {
        assert_eq!(1.0, mean([1.0]));
        assert_relative_eq!(2.0, mean([1.0, 3.0]));

        let values = [
            Time::new::<millisecond>(100.0),
            Time::new::<millisecond>(200.0),
            Time::new::<microsecond>(600_000.0),
        ];
        let result = mean(values);
        assert_relative_eq!(result.get::<millisecond>(), 300.0);
    }

    #[test]
    fn test_median() {
        assert_eq!(1.0, median([1.0]));
        assert_relative_eq!(2.0, median([1.0, 3.0]));

        let values = [
            Time::new::<millisecond>(100.0),
            Time::new::<millisecond>(200.0),
            Time::new::<microsecond>(600_000.0),
        ];
        let result = median(values);
        assert_relative_eq!(result.get::<millisecond>(), 200.0);

        let values = [
            Time::new::<millisecond>(100.0),
            Time::new::<millisecond>(200.0),
            Time::new::<microsecond>(300_000.0),
            Time::new::<microsecond>(600_000.0),
        ];
        let result = median(values);
        assert_relative_eq!(result.get::<millisecond>(), 250.0);
    }

    #[test]
    fn test_standard_deviation() {
        let values = [
            Time::new::<millisecond>(100.0),
            Time::new::<millisecond>(200.0),
            Time::new::<microsecond>(300_000.0),
        ];
        let result = standard_deviation(values);
        assert_relative_eq!(result.get::<millisecond>(), 100.0);
    }

    /// Quantiles match SciPy for integer and fractional degrees of freedom.
    #[test]
    fn t_quantiles_match_scipy() {
        // scipy.stats.t.ppf(0.975, df), from SciPy 1.18.1.
        for (df, expected) in [
            (1.0, 12.706204736174694),
            (1.1, 10.276801286281199),
            (1.5, 6.016663104427929),
            (2.0, 4.302652729749462),
            (2.5, 3.5746548420036817),
            (3.0, 3.1824463052837078),
            (5.0, 2.5705818356363146),
            (9.0, 2.262157162798205),
            (29.5, 2.043724966772122),
            (30.0, 2.0422724563012378),
            (100.0, 1.983971518523552),
            (1000.0, 1.9623390808264083),
            (1e6, 1.9599663568141068),
        ] {
            assert_relative_eq!(t_quantile(0.975, df), expected, max_relative = 1e-6);
        }
    }

    /// Return the comparison of two samples' means.
    fn compare_samples(a: &[f64], b: &[f64]) -> Option<Comparison> {
        compare(Moments::of(a), Moments::of(b))
    }

    /// Fieller's interval accounts for the reference's noise, so it is
    /// asymmetric, and swapping the samples gives the reciprocal interval.
    #[test]
    fn ratio_intervals_account_for_the_reference_noise() {
        // Reference values from root finding with scipy.
        let a = [50.0, 50.0, 150.0, 150.0];
        let b = [400.0; 4];
        let forward = compare_samples(&a, &b).unwrap();
        let backward = compare_samples(&b, &a).unwrap();
        assert_eq!(forward.diff, 300.0);
        assert_eq!(backward.diff, -300.0);
        assert_relative_eq!(forward.df, 3.0);
        assert_relative_eq!(forward.half_width, 91.8693115519, max_relative = 1e-9);
        let (low, high) = forward.ratio.unwrap();
        assert_relative_eq!(low, 2.08475235964, max_relative = 1e-9);
        assert_relative_eq!(high, 49.1963260616, max_relative = 1e-9);
        let (low, high) = backward.ratio.unwrap();
        assert_relative_eq!(low, 0.0203267211204, max_relative = 1e-9);
        assert_relative_eq!(high, 0.47967327888, max_relative = 1e-9);
        assert!(forward.is_significant() && backward.is_significant());

        // Overlapping samples have an interval that contains 1.
        let overlapping =
            compare_samples(&[100.0, 120.0, 105.0, 115.0], &[90.0, 110.0, 95.0, 105.0]).unwrap();
        let (low, high) = overlapping.ratio.unwrap();
        assert_relative_eq!(overlapping.df, 5.9463089972, max_relative = 1e-9);
        assert_relative_eq!(low, 0.78003980666, max_relative = 1e-9);
        assert_relative_eq!(high, 1.05716462086, max_relative = 1e-9);
        assert!(!overlapping.is_significant());

        // A ratio can't be negative, even if the interval would allow it.
        let near_zero = compare_samples(&[100.0; 4], &[0.0, 0.0, 0.0, 30.0]).unwrap();
        let (low, high) = near_zero.ratio.unwrap();
        assert_eq!(low, 0.0);
        assert_relative_eq!(high, 0.313683472896, max_relative = 1e-9);
    }

    /// Swapping the samples flips the difference, inverts the ratio's
    /// interval, and keeps the decision, which both intervals agree on.
    #[test]
    fn comparisons_are_symmetric_under_swapping() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..1000 {
            let a: Vec<f64> = (0..2 + (random() * 20.0) as usize)
                .map(|_| 10.0 + random())
                .collect();
            let b: Vec<f64> = (0..2 + (random() * 20.0) as usize)
                .map(|_| 10.0 * random() + 30.0 * random() * random())
                .collect();
            let forward = compare_samples(&a, &b).unwrap();
            let backward = compare_samples(&b, &a).unwrap();
            assert_eq!(forward.diff, -backward.diff);
            assert_relative_eq!(forward.df, backward.df, max_relative = 1e-12);
            assert_relative_eq!(forward.half_width, backward.half_width);
            assert_eq!(forward.is_significant(), backward.is_significant());

            let (low, high) = forward.ratio.unwrap();
            assert_eq!(forward.is_significant(), !(low..=high).contains(&1.0));
            if let Some((back_low, back_high)) = backward.ratio {
                assert_relative_eq!(back_low, 1.0 / high, max_relative = 1e-9);
                assert_relative_eq!(back_high, 1.0 / low, max_relative = 1e-9);
            } else {
                // Only a sample whose mean isn't significantly above zero has
                // no interval as a reference, and then the reciprocal
                // interval reaches zero.
                assert_eq!(low, 0.0);
            }
        }
    }

    /// Overlapping samples are not significantly different, separated ones are.
    #[test]
    fn distinguishes_overlapping_from_separated_samples() {
        let a = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert!(!compare_samples(&a, &[1.5, 2.5, 3.5, 4.5, 5.5])
            .unwrap()
            .is_significant());
        assert!(compare_samples(&a, &[11.0, 12.0, 13.0, 14.0, 15.0])
            .unwrap()
            .is_significant());
    }

    /// Single runs, zero variances, and zero or noisy reference means have
    /// defined results.
    #[test]
    fn comparisons_handle_degenerate_samples() {
        // A single run has no variance estimate.
        assert_eq!(compare_samples(&[1.0], &[1.0, 2.0]), None);
        assert_eq!(compare_samples(&[1.0, 2.0], &[1.0]), None);

        // Without variance, any difference is significant, and the ratio is
        // exact.
        let constant = compare_samples(&[5.0, 5.0], &[6.0, 6.0, 6.0]).unwrap();
        assert_eq!(constant.half_width, 0.0);
        assert_eq!(constant.ratio, Some((1.2, 1.2)));
        assert!(constant.is_significant());
        assert!(!compare_samples(&[5.0, 5.0], &[5.0, 5.0])
            .unwrap()
            .is_significant());

        // A zero reference mean has an interval of the difference only, in
        // either direction.
        let zero = compare_samples(&[0.0, 0.0, 0.0], &[1.0, 2.0, 3.0]).unwrap();
        assert_eq!(zero.diff, 2.0);
        assert_relative_eq!(zero.df, 2.0);
        assert_relative_eq!(
            zero.half_width,
            4.302652729749462 / 3.0_f64.sqrt(),
            max_relative = 1e-9
        );
        assert_eq!(zero.ratio, None);
        assert!(!zero.is_significant());
        let to_zero = compare_samples(&[1.0, 2.0, 3.0], &[0.0, 0.0, 0.0]).unwrap();
        assert_relative_eq!(to_zero.df, 2.0);
        assert!(!to_zero.is_significant());

        // So does a reference mean that isn't significantly above zero, even
        // if the difference is significant.
        let noisy = compare_samples(&[10.0, 190.0, 10.0, 190.0], &[400.0; 4]).unwrap();
        assert_eq!(noisy.ratio, None);
        assert_relative_eq!(noisy.half_width, 165.364760793337, max_relative = 1e-9);
        assert!(noisy.is_significant());
    }
}
