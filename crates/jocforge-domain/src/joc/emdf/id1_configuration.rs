// pattern: Functional Core
//! Measurement-receipt and explicit ID1-value projection to the selected configuration.

use crate::{
    meter::{
        measurement_receipt::ProgrammeMeasurementReceipt, measurement_selection::Id1PreferredValue,
    },
    numeric::{FiniteF32, r32_add, trunc_f32_to_i32},
    programme_metadata::{DeclaredProgrammeMetadata, ProgrammeMetadataOrigin},
    transaction::{AttemptId, ProgrammeId},
};
use serde_json::Value;

const ABSENT: i32 = -512;
const LOUDNESS_MIN: i32 = -116;
const LOUDNESS_MAX: i32 = 11;
const TRUE_PEAK_MIN: i32 = -232;
const TRUE_PEAK_MAX: i32 = 23;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Id1ConfigurationError {
    NonfiniteMeasurement,
    Numeric,
}

/// ID1 fields and their origin retained for all access units of a programme.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Id1ProgrammeConfiguration {
    Measured(Id1MeasurementConfiguration),
    Declared(DeclaredProgrammeMetadata),
}

impl From<Id1MeasurementConfiguration> for Id1ProgrammeConfiguration {
    fn from(measured: Id1MeasurementConfiguration) -> Self {
        Self::Measured(measured)
    }
}

impl Id1ProgrammeConfiguration {
    pub fn programme_id(&self) -> &ProgrammeId {
        match self {
            Self::Measured(value) => value.programme_id(),
            Self::Declared(value) => value.programme(),
        }
    }
    pub const fn attempt(&self) -> AttemptId {
        match self {
            Self::Measured(value) => value.attempt(),
            Self::Declared(value) => value.attempt(),
        }
    }
    pub fn json_values(&self) -> Vec<Value> {
        match self {
            Self::Measured(value) => value.json_values(),
            Self::Declared(_) => {
                // A fixed BSI dialnorm supplies no programme loudness or true-peak estimate.
                const NO_MEASUREMENT: [i64; 9] = [-2, 0, 0, 0, -512, -512, -512, -512, -512];
                NO_MEASUREMENT.into_iter().map(Value::from).collect()
            }
        }
    }
    pub const fn origin(&self) -> ProgrammeMetadataOrigin {
        match self {
            Self::Measured(value) => ProgrammeMetadataOrigin::Measured {
                terminal_meter_sha256: *value.meter_terminal_sha256(),
            },
            Self::Declared(value) => value.origin(),
        }
    }
    pub fn source_identity_sha256(&self) -> [u8; 32] {
        match self {
            Self::Measured(value) => *value.measurement_input_sha256(),
            Self::Declared(value) => value.identity().resource().input_sha256(),
        }
    }
    pub fn config_sha256(&self) -> [u8; 32] {
        match self {
            Self::Measured(value) => *value.measurement_config_sha256(),
            Self::Declared(value) => value.identity().normalized_configuration().config_sha256(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Id1MeasurementConfiguration {
    programme_id: ProgrammeId,
    attempt: AttemptId,
    values: [i64; 9],
    measurement_input_sha256: [u8; 32],
    measurement_config_sha256: [u8; 32],
    meter_terminal_sha256: [u8; 32],
}

impl Id1MeasurementConfiguration {
    #[allow(dead_code)] // The typed F06 closure is local; parent installation remains deferred.
    pub(crate) fn from_final_programme_measurement(
        receipt: &ProgrammeMeasurementReceipt,
    ) -> Result<Self, Id1ConfigurationError> {
        Self::from_measurement(receipt)
    }

    #[allow(dead_code)] // Shared conversion core for selected admission and isolated tests.
    fn from_measurement(
        receipt: &ProgrammeMeasurementReceipt,
    ) -> Result<Self, Id1ConfigurationError> {
        let preferred_value =
            Id1PreferredValue::from_public_result_kind(receipt.public_result_kind());
        let values = [
            -2,
            1,
            i64::from(preferred_value.value()),
            0,
            i64::from(half_db_code(receipt.itu_word(), false)?),
            i64::from(half_db_code(receipt.dialogue_word(), false)?),
            i64::from(ABSENT),
            i64::from(half_db_code(receipt.true_peak_word(), true)?),
            i64::from(ABSENT),
        ];
        Ok(Self {
            programme_id: receipt.programme_id().clone(),
            attempt: receipt.attempt(),
            values,
            measurement_input_sha256: *receipt.input_sha256(),
            measurement_config_sha256: *receipt.config_sha256(),
            meter_terminal_sha256: *receipt.meter_terminal_sha256(),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn from_measurement_for_test(
        receipt: &ProgrammeMeasurementReceipt,
    ) -> Result<Self, Id1ConfigurationError> {
        Self::from_measurement(receipt)
    }

    pub const fn values(&self) -> &[i64; 9] {
        &self.values
    }

    pub fn programme_id(&self) -> &ProgrammeId {
        &self.programme_id
    }

    pub const fn attempt(&self) -> AttemptId {
        self.attempt
    }

    pub fn json_values(&self) -> Vec<Value> {
        self.values.into_iter().map(Value::from).collect()
    }

    pub const fn measurement_input_sha256(&self) -> &[u8; 32] {
        &self.measurement_input_sha256
    }

    pub const fn measurement_config_sha256(&self) -> &[u8; 32] {
        &self.measurement_config_sha256
    }

    pub const fn meter_terminal_sha256(&self) -> &[u8; 32] {
        &self.meter_terminal_sha256
    }
}

pub fn half_db_code(word: u32, true_peak: bool) -> Result<i32, Id1ConfigurationError> {
    let value = FiniteF32::new(f32::from_bits(word))
        .map_err(|_| Id1ConfigurationError::NonfiniteMeasurement)?;
    let shifted = r32_add(
        value,
        FiniteF32::new(120.0).map_err(|_| Id1ConfigurationError::Numeric)?,
    )
    .map_err(|_| Id1ConfigurationError::Numeric)?;
    if shifted.value() <= f32::from_bits(0x3400_0000) {
        return Ok(ABSENT);
    }
    let doubled = r32_add(value, value).map_err(|_| Id1ConfigurationError::Numeric)?;
    let bias = if value.value() < 0.0 { -0.5 } else { 0.5 };
    let biased = r32_add(
        doubled,
        FiniteF32::new(bias).map_err(|_| Id1ConfigurationError::Numeric)?,
    )
    .map_err(|_| Id1ConfigurationError::Numeric)?;
    let integer = trunc_f32_to_i32(biased)
        .map_err(|_| Id1ConfigurationError::Numeric)?
        .value();
    let (minimum, maximum) = if true_peak {
        (TRUE_PEAK_MIN, TRUE_PEAK_MAX)
    } else {
        (LOUDNESS_MIN, LOUDNESS_MAX)
    };
    Ok(integer.clamp(minimum, maximum))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::measurement_receipt::{
        ProgrammeMeasurementReceipt, ProgrammeMeasurementReceiptInput,
    };

    const UNIT_VECTORS: &[u8] =
        include_bytes!("../../../tests/fixtures/f04_component/unit-vectors.json");

    #[test]
    fn approved_half_db_vectors_match_all_measurement_words() {
        let document: Value = serde_json::from_slice(UNIT_VECTORS).unwrap();
        let cases = document["cases"]
            .as_array()
            .expect("unit vector cases are an array")
            .iter()
            .filter(|case| case["entry_id"] == "id1-half-db");
        let mut checked = 0;
        for case in cases {
            let true_peak = case["input"]["true_peak"].as_bool().unwrap();
            let words = case["input"]["measurement_u32"].as_array().unwrap();
            let expected = case["expected"]["codes"].as_array().unwrap();
            assert_eq!(words.len(), expected.len());
            for (word, expected) in words.iter().zip(expected) {
                assert_eq!(
                    half_db_code(u32::try_from(word.as_u64().unwrap()).unwrap(), true_peak)
                        .unwrap(),
                    i32::try_from(expected.as_i64().unwrap()).unwrap()
                );
                checked += 1;
            }
        }
        assert_eq!(checked, 22);
    }

    #[test]
    fn measurement_receipt_projects_the_exact_nine_id1_fields() {
        let receipt =
            ProgrammeMeasurementReceipt::from_verified_prepass(ProgrammeMeasurementReceiptInput {
                programme_id: crate::transaction::test_programme_id("id1-measurement-test"),
                attempt: AttemptId::new(3),
                input_sha256: [0x11; 32],
                config_sha256: [0x22; 32],
                dialogue_word: (-23.0_f32).to_bits(),
                itu_word: (-24.0_f32).to_bits(),
                true_peak_word: (-1.0_f32).to_bits(),
                gating_kind: "LEVEL",
                selected_lufs_word: (-24.0_f32).to_bits(),
                meter_terminal_sha256: [0x33; 32],
                normal_callbacks: 4_247,
                zero_drains: 3,
                energy_windows: 6_794,
            })
            .unwrap();
        assert_eq!(receipt.public_result_kind().value(), 2);
        let configuration =
            Id1MeasurementConfiguration::from_final_programme_measurement(&receipt).unwrap();
        assert_eq!(
            configuration.values(),
            &[-2, 1, 0, 0, -48, -46, -512, -2, -512]
        );
        assert_eq!(configuration.measurement_input_sha256(), &[0x11; 32]);
        assert_eq!(configuration.measurement_config_sha256(), &[0x22; 32]);
        assert_eq!(configuration.meter_terminal_sha256(), &[0x33; 32]);
    }

    #[test]
    fn final_dialogue_public_measurement_kind_selects_id1_preferred() {
        let receipt =
            ProgrammeMeasurementReceipt::from_verified_prepass(ProgrammeMeasurementReceiptInput {
                programme_id: crate::transaction::test_programme_id("dialogue-gating-test"),
                attempt: AttemptId::new(0),
                input_sha256: [0x11; 32],
                config_sha256: [0x22; 32],
                dialogue_word: (-23.0_f32).to_bits(),
                itu_word: (-24.0_f32).to_bits(),
                true_peak_word: (-1.0_f32).to_bits(),
                gating_kind: "DIALOGUE",
                selected_lufs_word: (-24.0_f32).to_bits(),
                meter_terminal_sha256: [0x33; 32],
                normal_callbacks: 4_247,
                zero_drains: 3,
                energy_windows: 6_794,
            })
            .unwrap();
        assert_eq!(receipt.public_result_kind().value(), 1);
        assert_eq!(
            Id1MeasurementConfiguration::from_measurement(&receipt)
                .unwrap()
                .values()[2],
            1
        );
        let configuration =
            Id1MeasurementConfiguration::from_final_programme_measurement(&receipt).unwrap();
        assert_eq!(configuration.values()[2], 1);
    }

    #[test]
    fn ungated_public_result_kind_maps_preferred_false() {
        let receipt =
            ProgrammeMeasurementReceipt::from_verified_prepass(ProgrammeMeasurementReceiptInput {
                programme_id: crate::transaction::test_programme_id("ungated-id1-result-test"),
                attempt: AttemptId::new(0),
                input_sha256: [0x11; 32],
                config_sha256: [0x22; 32],
                dialogue_word: (-120.0_f32).to_bits(),
                itu_word: (-24.0_f32).to_bits(),
                true_peak_word: (-1.0_f32).to_bits(),
                gating_kind: "UNGATED",
                selected_lufs_word: (-24.0_f32).to_bits(),
                meter_terminal_sha256: [0x33; 32],
                normal_callbacks: 4_247,
                zero_drains: 3,
                energy_windows: 6_794,
            })
            .unwrap();
        assert_eq!(receipt.public_result_kind().value(), 0);
        let configuration =
            Id1MeasurementConfiguration::from_final_programme_measurement(&receipt).unwrap();
        assert_eq!(configuration.values()[2], 0);
    }
}
