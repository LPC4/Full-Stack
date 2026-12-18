//! Software IEEE arithmetic shared by both execution cores.

use rustc_apfloat::{
    Float as _, FloatConvert as _, Round, Status, StatusAnd,
    ieee::{Double, Single},
};

pub(super) fn rounding(rm: u8) -> Round {
    match rm {
        1 => Round::TowardZero,
        2 => Round::TowardNegative,
        3 => Round::TowardPositive,
        4 => Round::NearestTiesToAway,
        _ => Round::NearestTiesToEven,
    }
}

fn flags(status: Status) -> u8 {
    [
        (Status::INVALID_OP, 0x10),
        (Status::DIV_BY_ZERO, 0x08),
        (Status::OVERFLOW, 0x04),
        (Status::UNDERFLOW, 0x02),
        (Status::INEXACT, 0x01),
    ]
    .into_iter()
    .fold(0, |bits, (flag, bit)| {
        bits | if status.contains(flag) { bit } else { 0 }
    })
}

fn single(result: StatusAnd<Single>) -> (u64, u8) {
    let bits = if result.value.is_nan() {
        0x7fc0_0000
    } else {
        result.value.to_bits() as u64
    };
    (0xffff_ffff_0000_0000 | bits, flags(result.status))
}

fn double(result: StatusAnd<Double>) -> (u64, u8) {
    let bits = if result.value.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        result.value.to_bits() as u64
    };
    (bits, flags(result.status))
}

pub(super) fn binary_s(
    a: f32,
    b: f32,
    rm: u8,
    operation: fn(Single, Single, Round) -> StatusAnd<Single>,
) -> (u64, u8) {
    single(operation(
        Single::from_bits(u128::from(a.to_bits())),
        Single::from_bits(u128::from(b.to_bits())),
        rounding(rm),
    ))
}

pub(super) fn binary_d(
    a: f64,
    b: f64,
    rm: u8,
    operation: fn(Double, Double, Round) -> StatusAnd<Double>,
) -> (u64, u8) {
    double(operation(
        Double::from_bits(u128::from(a.to_bits())),
        Double::from_bits(u128::from(b.to_bits())),
        rounding(rm),
    ))
}

pub(super) fn fma_s(a: f32, b: f32, c: f32, rm: u8) -> (u64, u8) {
    single(Single::from_bits(u128::from(a.to_bits())).mul_add_r(
        Single::from_bits(u128::from(b.to_bits())),
        Single::from_bits(u128::from(c.to_bits())),
        rounding(rm),
    ))
}

pub(super) fn fma_d(a: f64, b: f64, c: f64, rm: u8) -> (u64, u8) {
    double(Double::from_bits(u128::from(a.to_bits())).mul_add_r(
        Double::from_bits(u128::from(b.to_bits())),
        Double::from_bits(u128::from(c.to_bits())),
        rounding(rm),
    ))
}

pub(super) fn sqrt_s(a: f32, rm: u8) -> (u64, u8) {
    let (result, _) = ieee_apsqrt::sqrt_accurate(a.to_bits(), rounding(rm));
    let bits = if f32::from_bits(result.value).is_nan() {
        0x7fc0_0000
    } else {
        result.value
    };
    (
        0xffff_ffff_0000_0000 | u64::from(bits),
        flags(result.status),
    )
}

pub(super) fn sqrt_d(a: f64, rm: u8) -> (u64, u8) {
    let (result, _) = ieee_apsqrt::sqrt_accurate(a.to_bits(), rounding(rm));
    let bits = if f64::from_bits(result.value).is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        result.value
    };
    (bits, flags(result.status))
}

pub(super) fn narrow(a: f64, rm: u8) -> (u64, u8) {
    let mut loses_info = false;
    single(Double::from_bits(u128::from(a.to_bits())).convert_r(rounding(rm), &mut loses_info))
}

#[cfg(test)]
mod tests {
    use crate::cpu::alu::*;

    #[test]
    fn directed_double_rounding_and_exact_exception_masks() {
        let half_ulp = 2f64.powi(-53);
        assert_eq!(fp_add_d(1.0, half_ulp, RM_RUP), (0x3ff0_0000_0000_0001, 1));
        assert_eq!(fp_add_d(1.0, half_ulp, RM_RNE), (1f64.to_bits(), 1));
        assert_eq!(fp_add_d(1.0, half_ulp, RM_RMM), (0x3ff0_0000_0000_0001, 1));
        assert_eq!(fp_div_d(1.0, 0.0, RM_RNE), (f64::INFINITY.to_bits(), 8));
        assert_eq!(
            fp_mul_d(f64::MIN_POSITIVE, 0.5, RM_RNE),
            (0x0008_0000_0000_0000, 0)
        );
        assert_eq!(fp_mul_d(f64::from_bits(1), 0.5, RM_RNE), (0, 3));
        assert_eq!(fp_div_s(1.0, -0.0, RM_RNE), (0xffff_ffff_ff80_0000, 8));
        assert_eq!(fp_div_s(1.0, 0.0, RM_RNE), (0xffff_ffff_7f80_0000, 8));
        assert_eq!(fp_div_s(-1.0, 0.0, RM_RNE), (0xffff_ffff_ff80_0000, 8));
        assert_eq!(fp_div_s(-1.0, -0.0, RM_RNE), (0xffff_ffff_7f80_0000, 8));
        assert_eq!(fp_sqrt_d(4.0, RM_RUP), (2f64.to_bits(), 0));
        assert_eq!(fp_sqrt_d(2.0, RM_RDN), (0x3ff6_a09e_667f_3bcc, 1));
        assert_eq!(fp_sqrt_d(2.0, RM_RUP), (0x3ff6_a09e_667f_3bcd, 1));
        assert_eq!(
            fp_fmadd_d(1.0, half_ulp, 1.0, RM_RUP),
            (0x3ff0_0000_0000_0001, 1)
        );
    }

    #[test]
    fn quiet_signaling_nan_and_signed_zero_rules() {
        let signaling = f32::from_bits(0x7f80_0001);
        assert_eq!(fp_feq_s(f32::NAN, 1.0), (0, 0));
        assert_eq!(fp_feq_s(signaling, 1.0), (0, 16));
        assert_eq!(fp_min_s(f32::NAN, 1.0), (0xffff_ffff_3f80_0000, 0));
        assert_eq!(fp_min_s(signaling, 1.0), (0xffff_ffff_3f80_0000, 16));
        assert_eq!(
            fp_add_s(signaling, 1.0, RM_RNE),
            (0xffff_ffff_7fc0_0000, 16)
        );
        assert_eq!(fp_add_s(f32::NAN, 1.0, RM_RNE), (0xffff_ffff_7fc0_0000, 0));
        assert_eq!(fp_min_d(0.0, -0.0), (0x8000_0000_0000_0000, 0));
        assert_eq!(fp_max_d(-0.0, 0.0), (0, 0));
        assert_eq!(fp_sqrt_s(-1.0, RM_RNE), (0xffff_ffff_7fc0_0000, 16));
        assert_eq!(fp_sqrt_d(-1.0, RM_RNE), (0x7ff8_0000_0000_0000, 16));
        assert_eq!(fp_sqrt_s(signaling, RM_RNE), (0xffff_ffff_7fc0_0000, 16));
        let signaling = f64::from_bits(0x7ff0_0000_0000_0001);
        assert_eq!(fp_feq_d(f64::NAN, 1.0), (0, 0));
        assert_eq!(fp_feq_d(signaling, 1.0), (0, 16));
        assert_eq!(fp_min_d(f64::NAN, 1.0), (1f64.to_bits(), 0));
        assert_eq!(fp_min_d(signaling, 1.0), (1f64.to_bits(), 16));
        assert_eq!(
            fp_add_d(signaling, 1.0, RM_RNE),
            (0x7ff8_0000_0000_0000, 16)
        );
    }
}
