//! A module for statistical outlier detection.
//!
//! References:
//! - Boris Iglewicz and David Hoaglin (1993), "Volume 16: How to Detect and Handle Outliers",
//!   The ASQC Basic References in Quality Control: Statistical Techniques, Edward F. Mykytka,
//!   Ph.D., Editor.

/// Minimum modified Z-score for a datapoint to be an outlier. Here, 1.4826 is a factor that
/// converts the MAD to an estimator for the standard deviation. The second factor is the number
/// of standard deviations.
pub const OUTLIER_THRESHOLD: f64 = 1.4826 * 10.0;

/// The smallest shift of a sample's mean by its outliers, relative to the mean
/// without them, that is worth a warning. A few outliers among many runs
/// shift the mean by much less.
const MIN_RELATIVE_SHIFT: f64 = 0.01;

/// Outliers of a sample and how they shift its mean.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlierShift {
    /// The number of outliers.
    pub count: usize,
    /// The number of values in the sample.
    pub total: usize,
    /// The mean of the values that are not outliers.
    pub inlier_mean: f64,
    /// The mean of all values.
    pub mean: f64,
}

/// Return the outliers of a sample (modified Z-score above
/// `OUTLIER_THRESHOLD` in either direction) if they shift its mean by at
/// least 1% of the mean without them. If that mean is zero, any shift counts.
pub fn outlier_shift(xs: &[f64]) -> Option<OutlierShift> {
    use crate::quantity::statistics::{mean, modified_zscores_f64};

    // Split the sample into outliers and inliers.
    if xs.is_empty() {
        return None;
    }
    let scores = modified_zscores_f64(xs);
    let inliers: Vec<f64> = xs
        .iter()
        .zip(&scores)
        .filter(|(_, score)| score.abs() <= OUTLIER_THRESHOLD)
        .map(|(&x, _)| x)
        .collect();
    let count = xs.len() - inliers.len();
    if count == 0 || inliers.is_empty() {
        return None;
    }

    // Compare the means with and without the outliers.
    let shift = OutlierShift {
        count,
        total: xs.len(),
        inlier_mean: mean(inliers.iter().copied()),
        mean: mean(xs.iter().copied()),
    };
    let difference = (shift.mean - shift.inlier_mean).abs();
    let noticeable = if shift.inlier_mean == 0.0 {
        difference > 0.0
    } else {
        difference >= MIN_RELATIVE_SHIFT * shift.inlier_mean.abs()
    };
    noticeable.then_some(shift)
}

/// Return the number of outliers in a given sample. Outliers are defined as data points with a
/// modified Z-score that is larger than `OUTLIER_THRESHOLD`.
#[cfg(test)]
pub fn num_outliers(xs: &[f64]) -> usize {
    use crate::quantity::statistics::modified_zscores_f64;

    if xs.is_empty() {
        return 0;
    }

    let scores = modified_zscores_f64(xs);
    scores
        .iter()
        .filter(|&&s| s.abs() > OUTLIER_THRESHOLD)
        .count()
}

#[test]
fn test_detect_outliers() {
    // Should not detect outliers in small samples
    assert_eq!(0, num_outliers(&[]));
    assert_eq!(0, num_outliers(&[50.0]));
    assert_eq!(0, num_outliers(&[1000.0, 0.0]));

    // Should not detect outliers in low-variance samples
    let xs = [-0.2, 0.0, 0.2];
    assert_eq!(0, num_outliers(&xs));

    // Should detect a single outlier
    let xs = [-0.2, 0.0, 0.2, 4.0];
    assert_eq!(1, num_outliers(&xs));

    // Should detect a single outlier
    let xs = [0.5, 0.30, 0.29, 0.31, 0.30];
    assert_eq!(1, num_outliers(&xs));

    // Should detect no outliers in sample drawn from normal distribution
    let xs = [
        2.33269488,
        1.42195907,
        -0.57527698,
        -0.31293437,
        2.2948158,
        0.75813273,
        -1.0712388,
        -0.96394741,
        -1.15897446,
        1.10976285,
    ];
    assert_eq!(0, num_outliers(&xs));

    // Should detect two outliers that were manually added
    let xs = [
        2.33269488,
        1.42195907,
        -0.57527698,
        -0.31293437,
        2.2948158,
        0.75813273,
        -1.0712388,
        -0.96394741,
        -1.15897446,
        1.10976285,
        20.0,
        -500.0,
    ];
    assert_eq!(2, num_outliers(&xs));
}

#[test]
fn test_detect_outliers_if_mad_becomes_0() {
    // See https://stats.stackexchange.com/q/339932
    let xs = [10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 100.0];
    assert_eq!(1, num_outliers(&xs));

    let xs = [10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 10.0, 100.0, 100.0];
    assert_eq!(2, num_outliers(&xs));
}

/// Outliers that shift the mean noticeably are reported in either direction.
#[test]
fn test_outliers_that_shift_the_mean() {
    // Spikes every seventh run raise the mean a lot.
    let mut spiky = vec![10.0; 30];
    for index in [3, 10, 17, 24] {
        spiky[index] = 100.0;
    }
    let shift = outlier_shift(&spiky).unwrap();
    assert_eq!((shift.count, shift.total), (4, 30));
    assert_eq!(shift.inlier_mean, 10.0);
    assert_eq!(shift.mean, 22.0);

    // A fast outlier lowers the mean.
    let shift = outlier_shift(&[100.0, 100.0, 100.0, 100.0, 10.0]).unwrap();
    assert_eq!(shift.inlier_mean, 100.0);
    assert_eq!(shift.mean, 82.0);

    // A few outliers among many runs barely move the mean.
    let mut steady: Vec<f64> = (0..1000)
        .map(|index| if index % 2 == 0 { 99.0 } else { 101.0 })
        .collect();
    steady.extend([200.0; 3]);
    assert_eq!(num_outliers(&steady), 3);
    assert_eq!(outlier_shift(&steady), None);

    // Without outliers, there is nothing to report.
    assert_eq!(outlier_shift(&[1.0, 2.0, 3.0]), None);
    assert_eq!(outlier_shift(&[]), None);
}

/// With a zero mean without outliers, any shift by outliers is reported.
#[test]
fn test_outliers_with_zero_inlier_mean() {
    let shift = outlier_shift(&[0.0, 0.0, 0.0, 0.0, 1.0]).unwrap();
    assert_eq!((shift.count, shift.total), (1, 5));
    assert_eq!(shift.inlier_mean, 0.0);
    assert_eq!(shift.mean, 0.2);
}
