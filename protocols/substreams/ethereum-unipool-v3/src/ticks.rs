//! The ticks a pair's logs name.
//!
//! A tick holds storage only after a log of the pair named it: its exec legs become nonzero only
//! through `ExecVersions._setTag`/`_bump`, at a placement (`OrderPlaced`), a pot booking
//! (`LiquidityDeposited`, `OrderFlipped`) or a fill of a tick already in the bitmap; a loan tick's
//! only at a borrow (`Loan`), a move (`LoanTickMoved`) or the liquidation of a populated tick; a
//! cell's at a deposit. So the ticks these sixteen events name since the pair's creation are every
//! tick a state can hold.
//!
//! Decoded by position rather than through Abigen bindings: `OrderPlaced`, `ExecBucketUpdated`
//! and others carry a struct of more than 12 fields, and Abigen derives `Debug` and `PartialEq` on
//! tuples, which Rust implements up to 12. Each topic is checked against its signature in the
//! tests.

use hex_literal::hex;
use substreams_ethereum::pb::eth::v2::Log;

/// Where an event carries its tick.
#[derive(Clone, Copy, Debug)]
enum At {
    Topic(usize),
    /// A word of the data: the events' structs are static, so their fields are head words.
    DataWord(usize),
}

/// Whether the word is a `TickId` (the tick in its top 24 bits) or an `int24`.
#[derive(Clone, Copy, Debug)]
enum Encoding {
    TickId,
    Int24,
}

struct Source {
    topic0: [u8; 32],
    at: At,
    encoding: Encoding,
}

const fn s(topic0: [u8; 32], at: At, encoding: Encoding) -> Source {
    Source { topic0, at, encoding }
}

use At::{DataWord, Topic};
use Encoding::{Int24, TickId};

/// The events of the pair that name a tick.
const SOURCES: &[Source] = &[
    // OrderPlaced(address indexed owner, uint256 indexed orderId, OrderPlacedData data):
    // data.bucketTickId
    s(
        hex!("e73017f2fabf0bbff329037d9d2122f2f7ed3259615f5f14b231263e9e4db633"),
        DataWord(2),
        TickId,
    ),
    // OrderCancelled(address indexed owner, uint256 indexed orderId, OrderCancelledData data):
    // data.bucketTickId
    s(
        hex!("ad68cac393f7e2ce613355982ef7a5adc1d38bcbe9500b3bd31daecc37247893"),
        DataWord(0),
        TickId,
    ),
    // OrderFilled(uint256 indexed bucketTickId, OrderFilledData data)
    s(hex!("ddcf734117ac55fb6c556a9c19b580e8aa8c89be5ad4838462f6965568865e1a"), Topic(1), TickId),
    // OrderFlipped(int24 indexed tick, bool indexed fromToken0, uint128, uint128, uint232)
    s(hex!("7797b54d2140319b3c32233b120a7eb3f5542c5fee90acfbb04d18556b6bb448"), Topic(1), Int24),
    // FlipCellUpdated(int24 indexed tick, uint128, uint128, uint128, uint64)
    s(hex!("7fd941fd332a5ab2107b77aaef158f24a07dcea0ffce6db607462683e82e38f4"), Topic(1), Int24),
    // LiquidityDeposited(address indexed owner, int24 indexed tick, ...)
    s(hex!("9ebc87034089ff77fb6762f82e2dd4ee9b6d444420098beaee21c64f930d93ad"), Topic(2), Int24),
    // LiquidityRedeemed(address indexed owner, int24 indexed tick, ...)
    s(hex!("099c13021039084534c8d92d1bacac5f2ecf1e98f6320c46b128425ff8b1997c"), Topic(2), Int24),
    // LiquidityTransferred(address indexed from, address indexed to, int24 indexed tick, ...)
    s(hex!("c8fb24ca917ee5e56185d867ba0318bf4e08ae273ec78dacc03494dc1f800a05"), Topic(3), Int24),
    // ExecBucketUpdated(uint256 indexed bucketTickId, ExecBucketUpdateData data)
    s(hex!("cf6a1ff36466eb7a4ce22d64e790023a5cd60703a5270709c11daab06d7ce3ea"), Topic(1), TickId),
    // ExecBucketPotUpdated(uint256 indexed bucketTickId, bool, uint256)
    s(hex!("858216cbc382e424c492c3b39a45dbfd27887bcc82930bb50ae28978f529702a"), Topic(1), TickId),
    // ExecBucketRescaled(uint256 indexed bucketTickId, ExecBucketRescaleData data)
    s(hex!("ac7a3699988146912f9166691bdff07bcfeab5c1772b38d01f2379f38f9eae6f"), Topic(1), TickId),
    // OutputOwedUpdated(uint256 indexed bucketTickId, bool, bool, uint256)
    s(hex!("f86e391df3a663b688d609739c387bbbb6ee22aa5df83c2cfd7370502324f555"), Topic(1), TickId),
    // Loan(address indexed owner, address indexed to, uint256 indexed loanId, LoanData data):
    // data.tickId
    s(
        hex!("4cc7f6c42ec84b62c3057f7f9ed115f8aaa209b70cd7bdcd3adc058c5577c76a"),
        DataWord(1),
        TickId,
    ),
    // LoanTickMoved(address indexed owner, uint256 indexed loanId, address indexed caller,
    // LoanTickMovedData data): data.fromTickId and data.toTickId
    s(
        hex!("e77b445d07825d0f3788917f7b407cbcac7d5e66a8b53a2a2b86c82978fb7f9b"),
        DataWord(1),
        TickId,
    ),
    s(
        hex!("e77b445d07825d0f3788917f7b407cbcac7d5e66a8b53a2a2b86c82978fb7f9b"),
        DataWord(2),
        TickId,
    ),
    // LiquidatedTick(uint256 indexed tickId, ...)
    s(hex!("8387e95489ab43aa5cd9a263a3f786386f79ce27a123e4cffce8615a61f33bec"), Topic(1), TickId),
    // TickDataUpdated(uint256 indexed tickId, ...)
    s(hex!("98bfd36fcc5b1ec045bb0a24b74faf8335a033487788d7608722bd00380fc4fc"), Topic(1), TickId),
];

/// The ticks a log of the pair names: none for a log of another event, or one too short to hold
/// its tick (the pair never emits one, and nothing is read past what is there).
pub fn ticks_of_log(log: &Log) -> Vec<i32> {
    let Some(topic0) = log.topics.first() else {
        return vec![];
    };
    SOURCES
        .iter()
        .filter(|source| source.topic0.as_slice() == topic0.as_slice())
        .filter_map(|source| {
            let word = match source.at {
                At::Topic(i) => log.topics.get(i)?.as_slice(),
                At::DataWord(i) => log.data.get(32 * i..32 * (i + 1))?,
            };
            if word.len() != 32 {
                return None;
            }
            let top = match source.encoding {
                Encoding::TickId => [word[0], word[1], word[2]],
                Encoding::Int24 => [word[29], word[30], word[31]],
            };
            Some(int24(top))
        })
        .collect()
}

/// A big-endian `int24`, sign-extended.
pub fn int24(bytes: [u8; 3]) -> i32 {
    let fill = if bytes[0] & 0x80 != 0 { 0xff } else { 0 };
    i32::from_be_bytes([fill, bytes[0], bytes[1], bytes[2]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::keccak;

    /// The topics are the keccak of the canonical signatures of these events in the ABI of the
    /// deployed implementation `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7`.
    #[test]
    fn topics_match_the_signatures() {
        let signatures = [
            "OrderPlaced(address,uint256,(bool,bool,uint256,uint256,uint128,uint256,uint256,uint256,uint256,uint128,uint128,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256))",
            "OrderCancelled(address,uint256,(uint256,bool,bool,bool,uint128,uint256,uint128,uint128,uint128))",
            "OrderFilled(uint256,(bool,bool,uint256,uint256,uint256,uint256,bool,uint256,uint256,uint256,uint256))",
            "OrderFlipped(int24,bool,uint128,uint128,uint232)",
            "FlipCellUpdated(int24,uint128,uint128,uint128,uint64)",
            "LiquidityDeposited(address,int24,uint128,uint128,uint128,uint128,uint64,uint128,uint128,uint128)",
            "LiquidityRedeemed(address,int24,uint128,uint128,uint128,uint128,uint128,uint128,uint128)",
            "LiquidityTransferred(address,address,int24,uint128,uint128,uint128,uint64)",
            "ExecBucketUpdated(uint256,(bool,bool,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256))",
            "ExecBucketPotUpdated(uint256,bool,uint256)",
            "ExecBucketRescaled(uint256,(bool,bool,uint64,uint256,uint256,uint256,uint256,uint256,uint256))",
            "OutputOwedUpdated(uint256,bool,bool,uint256)",
            "Loan(address,address,uint256,(bool,uint256,uint128,uint128,bool,uint128,uint128,uint256,uint128))",
            "LoanTickMoved(address,uint256,address,(bool,uint256,uint256,uint128,uint128))",
            "LoanTickMoved(address,uint256,address,(bool,uint256,uint256,uint128,uint128))",
            "LiquidatedTick(uint256,bool,uint256,uint128,uint128,uint128,uint128,uint256,uint128)",
            "TickDataUpdated(uint256,bool,uint256,uint128,uint128,uint128,uint128,uint256)",
        ];
        assert_eq!(signatures.len(), SOURCES.len());
        for (signature, source) in signatures.iter().zip(SOURCES) {
            assert_eq!(keccak(signature.as_bytes()), source.topic0, "{signature}");
        }
    }

    fn word(top: [u8; 3]) -> Vec<u8> {
        let mut w = vec![0u8; 32];
        w[..3].copy_from_slice(&top);
        w
    }

    #[test]
    fn reads_a_tick_id_topic_and_an_int24_topic() {
        let filled = Log {
            topics: vec![SOURCES[2].topic0.to_vec(), word([0xff, 0xff, 0xcf])],
            ..Default::default()
        };
        assert_eq!(ticks_of_log(&filled), vec![-49]);

        let mut int24_word = vec![0xff; 32];
        int24_word[31] = 0xcf;
        let deposited = Log {
            topics: vec![SOURCES[5].topic0.to_vec(), vec![0; 32], int24_word],
            ..Default::default()
        };
        assert_eq!(ticks_of_log(&deposited), vec![-49]);
    }

    #[test]
    fn reads_both_ticks_of_a_move() {
        let mut data = vec![0u8; 32 * 5];
        data[32..35].copy_from_slice(&[0, 0, 7]);
        data[64..67].copy_from_slice(&[0, 0, 9]);
        let moved = Log { topics: vec![SOURCES[13].topic0.to_vec()], data, ..Default::default() };
        assert_eq!(ticks_of_log(&moved), vec![7, 9]);
    }

    #[test]
    fn a_short_log_names_nothing() {
        let truncated = Log {
            topics: vec![SOURCES[0].topic0.to_vec()],
            data: vec![0; 64],
            ..Default::default()
        };
        assert!(ticks_of_log(&truncated).is_empty());
        assert!(ticks_of_log(&Log::default()).is_empty());
    }
}
