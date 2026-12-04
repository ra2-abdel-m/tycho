// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! Solidity 0.8's checked operators have no library to call: their reference is the language's
//! definition (the exact result when it fits the type, else `Panic(0x11)`; a zero divisor
//! `Panic(0x12)`; int256 division truncates toward zero). This test holds the port to that
//! definition on 512-bit integers, over every edge of both types and random operands of every width
//! (from a fixed xorshift). The unit vectors of the curve exercise the same operators inside the
//! deployed functions.

use ruint::Uint;

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint as fp,
    revert::{PANIC_DIV_BY_ZERO, PANIC_OVERFLOW},
    Revert, U256,
};

type U512 = Uint<512, 8>;

const P11: Revert = Revert::Panic(PANIC_OVERFLOW);
const P12: Revert = Revert::Panic(PANIC_DIV_BY_ZERO);

/// A signed integer of the reference: a sign and a 512-bit magnitude.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Big {
    neg: bool,
    mag: U512,
}

impl Big {
    fn from_u256(w: U256) -> Self {
        let [a, b, c, d] = w.into_limbs();
        Self { neg: false, mag: U512::from_limbs([a, b, c, d, 0, 0, 0, 0]) }
    }

    /// The int256 word's value.
    fn from_signed(w: U256) -> Self {
        if w.bit(255) {
            Self::from_u256(w.wrapping_neg()).negate()
        } else {
            Self::from_u256(w)
        }
    }

    fn negate(self) -> Self {
        if self.mag.is_zero() {
            self
        } else {
            Self { neg: !self.neg, mag: self.mag }
        }
    }

    fn add(self, o: Self) -> Self {
        if self.neg == o.neg {
            return Self { neg: self.neg, mag: self.mag + o.mag };
        }
        if self.mag >= o.mag {
            Self { neg: self.neg, mag: self.mag - o.mag }
        } else {
            Self { neg: o.neg, mag: o.mag - self.mag }
        }
        .normalized()
    }

    fn normalized(self) -> Self {
        if self.mag.is_zero() {
            Self { neg: false, mag: self.mag }
        } else {
            self
        }
    }

    fn sub(self, o: Self) -> Self {
        self.add(o.negate())
    }

    fn mul(self, o: Self) -> Self {
        Self { neg: self.neg != o.neg, mag: self.mag * o.mag }.normalized()
    }

    /// Truncated toward zero, as Solidity's int256 `/` and uint256 `/`.
    fn quo(self, o: Self) -> Self {
        Self { neg: self.neg != o.neg, mag: self.mag / o.mag }.normalized()
    }

    fn rem(self, o: Self) -> Self {
        Self { neg: self.neg, mag: self.mag % o.mag }.normalized()
    }

    fn fits_u256(self) -> bool {
        !self.neg && self.mag < (U512::ONE << 256)
    }

    fn fits_i256(self) -> bool {
        let lim = U512::ONE << 255;
        if self.neg {
            self.mag <= lim
        } else {
            self.mag < lim
        }
    }

    /// The value as its 256-bit word (two's complement when negative); the caller checked it fits.
    fn word(self) -> U256 {
        let [a, b, c, d, ..] = self.mag.into_limbs();
        let m = U256::from_limbs([a, b, c, d]);
        if self.neg {
            m.wrapping_neg()
        } else {
            m
        }
    }
}

/// A fixed xorshift64*, so the random operands are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0
            .wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// The edge values of both types plus random words of every width, both signs (as int256 words).
fn operands(r: &mut Rng) -> Vec<U256> {
    let one = U256::ONE;
    let mut out = vec![
        U256::ZERO,
        one,
        U256::from(2u64),
        U256::MAX,          // -1, and 2^256 - 1
        U256::MAX - one,    // -2, and 2^256 - 2
        (one << 255) - one, // int256 max
        one << 255,         // int256 min, and 2^255
        (one << 255) + one, // int256 min + 1
        one << 128,
        one << 127,
    ];
    let mut bits = 1;
    while bits <= 256 {
        let v = U256::from_limbs([r.next(), r.next(), r.next(), r.next()]) >> (256 - bits);
        out.push(v);
        out.push(v.wrapping_neg());
        bits += 9;
    }
    out
}

fn expect(
    op: &str,
    a: U256,
    b: U256,
    got: crate::evm::protocol::unipool_v3::pair::Result<U256>,
    want: Option<Big>,
    err: Option<Revert>,
    signed: bool,
) {
    match (got, err) {
        (Err(e), Some(w)) => assert_eq!(e, w, "{op}({a}, {b})"),
        (Ok(z), Some(w)) => panic!("{op}({a}, {b}): want {w}, got {z}"),
        (Err(e), None) => panic!("{op}({a}, {b}): want {want:?}, got {e}"),
        (Ok(z), None) => {
            let want = want.expect("a value").word();
            assert_eq!(z, want, "{op}({a}, {b}) signed={signed}");
        }
    }
}

#[test]
fn checked_unsigned() {
    let mut r = Rng(0x0b_0c_0d_0e_0f_10_11_12);
    let ops = operands(&mut r);
    for &x in &ops {
        for &y in &ops {
            let (a, b) = (Big::from_u256(x), Big::from_u256(y));
            let sum = a.add(b);
            expect("add", x, y, fp::add(x, y), Some(sum), (!sum.fits_u256()).then_some(P11), false);
            let diff = a.sub(b);
            expect(
                "sub",
                x,
                y,
                fp::sub(x, y),
                Some(diff),
                (!diff.fits_u256()).then_some(P11),
                false,
            );
            let prod = a.mul(b);
            expect(
                "mul",
                x,
                y,
                fp::mul(x, y),
                Some(prod),
                (!prod.fits_u256()).then_some(P11),
                false,
            );
            if y.is_zero() {
                expect("div", x, y, fp::div(x, y), None, Some(P12), false);
                expect("rem", x, y, fp::rem(x, y), None, Some(P12), false);
            } else {
                expect("div", x, y, fp::div(x, y), Some(a.quo(b)), None, false);
                expect("rem", x, y, fp::rem(x, y), Some(a.rem(b)), None, false);
            }
            if let Ok(small) = u64::try_from(y) {
                expect(
                    "add_u",
                    x,
                    y,
                    fp::add_u(x, small),
                    Some(sum),
                    (!sum.fits_u256()).then_some(P11),
                    false,
                );
                expect(
                    "sub_u",
                    x,
                    y,
                    fp::sub_u(x, small),
                    Some(diff),
                    (!diff.fits_u256()).then_some(P11),
                    false,
                );
                expect(
                    "mul_u",
                    x,
                    y,
                    fp::mul_u(x, small),
                    Some(prod),
                    (!prod.fits_u256()).then_some(P11),
                    false,
                );
                if small == 0 {
                    expect("div_u", x, y, fp::div_u(x, small), None, Some(P12), false);
                } else {
                    expect("div_u", x, y, fp::div_u(x, small), Some(a.quo(b)), None, false);
                }
            }
            // the 512-bit product, high and low words
            let (hi, lo) = fp::full_mul(x, y);
            let [l0, l1, l2, l3] = lo.into_limbs();
            let [h0, h1, h2, h3] = hi.into_limbs();
            assert_eq!(
                U512::from_limbs([l0, l1, l2, l3, h0, h1, h2, h3]),
                prod.mag,
                "full_mul({x}, {y})"
            );
        }
    }
}

#[test]
fn checked_signed() {
    let mut r = Rng(0x0d_0e_0f_10_11_12_13_14);
    let ops = operands(&mut r);
    let outside = |v: Big| (!v.fits_i256()).then_some(P11);
    for &x in &ops {
        let a = Big::from_signed(x);
        let neg = a.negate();
        expect("neg", x, x, fp::neg(x), Some(neg), outside(neg), true);
        for &y in &ops {
            let b = Big::from_signed(y);
            let sum = a.add(b);
            expect("sadd", x, y, fp::sadd(x, y), Some(sum), outside(sum), true);
            let diff = a.sub(b);
            expect("ssub", x, y, fp::ssub(x, y), Some(diff), outside(diff), true);
            let prod = a.mul(b);
            expect("smul", x, y, fp::smul(x, y), Some(prod), outside(prod), true);
            if y.is_zero() {
                expect("sdiv", x, y, fp::sdiv(x, y), None, Some(P12), true);
                assert_eq!(fp::sdiv_raw(x, y), U256::ZERO, "sdiv_raw({x}, 0) is the EVM's 0");
                continue;
            }
            let q = a.quo(b);
            expect("sdiv", x, y, fp::sdiv(x, y), Some(q), outside(q), true);
            if q.fits_i256() {
                assert_eq!(fp::sdiv_raw(x, y), q.word(), "sdiv_raw({x}, {y})");
            }
            assert_eq!(fp::slt(x, y), !b.sub(a).neg && a != b, "slt({x}, {y})");
        }
    }
    // the EVM's sdiv wraps min / -1 to min (no panic outside checked code)
    let min = U256::ONE << 255;
    assert_eq!(fp::sdiv_raw(min, U256::MAX), min);
}
