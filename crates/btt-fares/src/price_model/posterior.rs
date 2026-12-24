//! A Bayesian linear regression with a normal prior that learns from one observation at a time
//! and forgets old observations by decaying towards its prior.

use nalgebra::{Cholesky, DMatrix, DMatrixView, DVector};

/// A sparse feature vector as pairs of a feature index and its value.
pub(crate) type SparseFeatures = [(usize, f64)];

/// The posterior of the weights of a linear regression, with the prior it decays towards.
///
/// The precision matrix and the information vector are the exact state. The mean and the
/// covariance follow from them and are kept up to date, so a prediction needs no solve.
#[derive(Debug, Clone)]
pub(crate) struct Posterior {
    /// Prior mean of each weight.
    prior_mean: DVector<f64>,
    /// Prior precision of each weight. The prior has no correlations, so this is its diagonal.
    prior_precision: DVector<f64>,
    /// Precision matrix of the posterior, `Λ`.
    precision: DMatrix<f64>,
    /// Information vector of the posterior, `h = Λ μ`.
    information: DVector<f64>,
    /// Posterior mean `μ`.
    mean: DVector<f64>,
    /// Posterior covariance `Σ = Λ⁻¹`.
    covariance: DMatrix<f64>,
}

impl Posterior {
    /// Creates a posterior with no weights.
    pub(crate) fn new() -> Self {
        Self {
            prior_mean: DVector::zeros(0),
            prior_precision: DVector::zeros(0),
            precision: DMatrix::zeros(0, 0),
            information: DVector::zeros(0),
            mean: DVector::zeros(0),
            covariance: DMatrix::zeros(0, 0),
        }
    }

    /// Returns the number of weights.
    pub(crate) fn len(&self) -> usize {
        self.mean.len()
    }

    /// Adds weights with the mean and the standard deviation of their priors. The index of the
    /// first one is the number of weights before the call.
    ///
    /// No observation has involved the new weights yet, so their posterior is their prior and
    /// they have no correlation with the other weights. Each call copies both matrices, so one
    /// call with many weights is cheaper than many calls.
    pub(crate) fn add_weights(&mut self, priors: &[(f64, f64)]) {
        if priors.is_empty() {
            return;
        }
        let first_index = self.len();
        let size = first_index + priors.len();
        self.prior_mean.resize_vertically_mut(size, 0.0);
        self.prior_precision.resize_vertically_mut(size, 0.0);
        self.information.resize_vertically_mut(size, 0.0);
        self.mean.resize_vertically_mut(size, 0.0);
        self.precision.resize_mut(size, size, 0.0);
        self.covariance.resize_mut(size, size, 0.0);
        for (index, &(mean, standard_deviation)) in (first_index..).zip(priors) {
            let precision = 1.0 / (standard_deviation * standard_deviation);
            self.prior_mean[index] = mean;
            self.prior_precision[index] = precision;
            self.information[index] = precision * mean;
            self.mean[index] = mean;
            self.precision[(index, index)] = precision;
            self.covariance[(index, index)] = 1.0 / precision;
        }
    }

    /// Returns the mean `xᵀ μ` and the variance `xᵀ Σ x` of the prediction for a feature vector.
    pub(crate) fn moments(&self, features: &SparseFeatures) -> (f64, f64) {
        let mean = features
            .iter()
            .map(|&(index, value)| value * self.mean[index])
            .sum();
        let variance = features
            .iter()
            .flat_map(|&(row, row_value)| {
                features.iter().map(move |&(column, column_value)| {
                    row_value * column_value * self.covariance[(row, column)]
                })
            })
            .sum();
        (mean, variance)
    }

    /// Learns from one observation `y` of a feature vector with a noise variance.
    ///
    /// The precision and the information gain the observation exactly. The mean and the
    /// covariance follow through the Sherman-Morrison formula, which costs d² and needs no
    /// factorization.
    pub(crate) fn observe(&mut self, features: &SparseFeatures, y: f64, noise_variance: f64) {
        for &(row, row_value) in features {
            self.information[row] += row_value * y / noise_variance;
            for &(column, column_value) in features {
                self.precision[(row, column)] += row_value * column_value / noise_variance;
            }
        }
        // The column `Σ x`, which the covariance loses a multiple of.
        let mut covariance_column = DVector::zeros(self.len());
        for &(index, value) in features {
            covariance_column.axpy(value, &self.covariance.column(index), 1.0);
        }
        let (predicted, variance) = self.moments(features);
        let denominator = noise_variance + variance;
        self.mean
            .axpy((y - predicted) / denominator, &covariance_column, 1.0);
        // A weight that has no correlation with the features has a zero in the column, and its
        // covariances stay as they are.
        for (index, &value) in covariance_column.iter().enumerate() {
            if value != 0.0 {
                self.covariance.column_mut(index).axpy(
                    -value / denominator,
                    &covariance_column,
                    1.0,
                );
            }
        }
    }

    /// Moves the posterior towards the prior, keeping `data_weight` of what the observations
    /// added, and recomputes the mean and the covariance from the precision.
    ///
    /// Moving towards the prior adds a full-rank term to the precision, so this inverts the whole
    /// matrix. The inversion also clears the rounding errors that the rank-one updates of
    /// the covariance collect.
    pub(crate) fn decay(&mut self, data_weight: f64) {
        let prior_weight = 1.0 - data_weight;
        self.precision *= data_weight;
        for index in 0..self.len() {
            let precision = self.prior_precision[index];
            self.precision[(index, index)] += prior_weight * precision;
            self.information[index] = data_weight * self.information[index]
                + prior_weight * precision * self.prior_mean[index];
        }
        self.refactor();
    }

    /// Recomputes the mean and the covariance from the precision and the information.
    pub(crate) fn refactor(&mut self) {
        // The prior keeps the precision positive definite, so the inversion only fails on a
        // matrix that rounding has broken, and then the current mean and covariance stay.
        if let Some(covariance) = inverse(self.precision.as_view()) {
            self.mean = &covariance * &self.information;
            self.covariance = covariance;
        }
    }
}

/// The number of rows up to which `inverse` uses a Cholesky factorization.
const LARGEST_FACTORED_SIZE: usize = 48;

/// Returns the inverse of a symmetric positive definite matrix, or nothing when the matrix is not
/// positive definite.
///
/// This is the block inversion with the Schur complement. Nearly all of its work is in matrix
/// products, which `nalgebra` computes several times faster than a triangular solve.
fn inverse(matrix: DMatrixView<'_, f64>) -> Option<DMatrix<f64>> {
    let size = matrix.nrows();
    if size <= LARGEST_FACTORED_SIZE {
        return Cholesky::new(matrix.clone_owned()).map(|factor| factor.inverse());
    }
    let first = size / 2;
    let second = size - first;
    let first_inverse = inverse(matrix.view((0, 0), (first, first)).as_view())?;
    let coupling = matrix.view((0, first), (first, second));
    let projection = &first_inverse * coupling;
    let complement = matrix.view((first, first), (second, second)) - coupling.tr_mul(&projection);
    let second_inverse = inverse(complement.as_view())?;
    let corner = -(&projection * &second_inverse);
    let mut result = DMatrix::zeros(size, size);
    result
        .view_mut((0, 0), (first, first))
        .copy_from(&(first_inverse - &corner * projection.transpose()));
    result
        .view_mut((0, first), (first, second))
        .copy_from(&corner);
    result
        .view_mut((first, 0), (second, first))
        .copy_from(&corner.transpose());
    result
        .view_mut((first, first), (second, second))
        .copy_from(&second_inverse);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fits `y = 2 + 3 t` with a wide prior and checks the mean against least squares.
    #[test]
    fn many_observations_find_the_least_squares_line() {
        let mut posterior = Posterior::new();
        let (intercept, slope) = (0, 1);
        posterior.add_weights(&[(0.0, 100.0); 2]);
        for step in 0..20 {
            let t = f64::from(step) / 4.0;
            posterior.observe(&[(intercept, 1.0), (slope, t)], 2.0 + 3.0 * t, 0.01);
        }
        assert!((posterior.mean[intercept] - 2.0).abs() < 1e-3);
        assert!((posterior.mean[slope] - 3.0).abs() < 1e-3);
    }

    #[test]
    fn the_updated_covariance_matches_the_inverse_of_the_precision() {
        let mut posterior = Posterior::new();
        let (first, second) = (0, 1);
        posterior.add_weights(&[(1.0, 0.5), (-1.0, 0.3)]);
        posterior.observe(&[(first, 1.0), (second, 2.0)], 0.4, 0.09);
        posterior.observe(&[(first, 1.0)], 1.5, 0.09);
        let updated_mean = posterior.mean.clone();
        let updated_covariance = posterior.covariance.clone();
        posterior.refactor();
        assert!((updated_mean - &posterior.mean).amax() < 1e-9);
        assert!((updated_covariance - &posterior.covariance).amax() < 1e-9);
    }

    #[test]
    fn a_full_decay_returns_to_the_prior() {
        let mut posterior = Posterior::new();
        let weight = 0;
        posterior.add_weights(&[(1.0, 0.5)]);
        posterior.observe(&[(weight, 1.0)], 3.0, 0.01);
        assert!(posterior.mean[weight] > 2.5);
        posterior.decay(0.0);
        assert!((posterior.mean[weight] - 1.0).abs() < 1e-12);
        assert!((posterior.covariance[(weight, weight)] - 0.25).abs() < 1e-12);
    }

    #[test]
    fn a_new_weight_keeps_the_others_as_they_are() {
        let mut posterior = Posterior::new();
        let (first, second) = (0, 1);
        posterior.add_weights(&[(0.0, 1.0)]);
        posterior.observe(&[(first, 1.0)], 2.0, 0.5);
        let mean = posterior.mean[first];
        posterior.add_weights(&[(5.0, 2.0)]);
        assert!((posterior.mean[first] - mean).abs() < 1e-12);
        assert!((posterior.mean[second] - 5.0).abs() < 1e-12);
        assert!(posterior.covariance[(first, second)].abs() < 1e-12);
        assert!((posterior.covariance[(second, second)] - 4.0).abs() < 1e-12);
    }

    #[test]
    fn the_inverse_of_a_large_matrix_matches_its_factorization() {
        // An odd size above two block divisions, with a value outside the diagonal in each row.
        let size = 4 * LARGEST_FACTORED_SIZE + 3;
        let matrix = DMatrix::from_fn(size, size, |row, column| {
            // The indices are small, so the conversion is exact.
            #[expect(clippy::cast_precision_loss)]
            let distance = row.abs_diff(column) as f64;
            0.8_f64.powf(distance) + if row == column { 1.0 } else { 0.0 }
        });
        let result = inverse(matrix.as_view()).unwrap();
        let expected = Cholesky::new(matrix).unwrap().inverse();
        assert!((result - expected).amax() < 1e-10);
    }

    #[test]
    fn a_matrix_that_is_not_positive_definite_has_no_inverse() {
        let mut matrix = DMatrix::<f64>::identity(100, 100);
        matrix[(70, 70)] = -1.0;
        assert!(inverse(matrix.as_view()).is_none());
    }
}
