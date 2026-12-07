//! The ticks a pair's logs name.
//!
//! A tick holds storage only after one of these four events named it: an order placed, liquidity
//! deposited, a loan taken or moved. Every other action is on a tick that holds storage already.
//!
//! Decoded by position rather than through Abigen bindings: some carry a struct of more than 12
//! fields, and Abigen derives `Debug` and `PartialEq` on tuples, which Rust implements up to 12.

use hex_literal::hex;
use substreams_ethereum::pb::eth::v2::Log;

/// `OrderPlaced(address indexed owner, uint256 indexed orderId, OrderPlacedData data)`
const ORDER_PLACED: [u8; 32] =
    hex!("e73017f2fabf0bbff329037d9d2122f2f7ed3259615f5f14b231263e9e4db633");
/// `LiquidityDeposited(address indexed owner, int24 indexed tick, ...)`
const LIQUIDITY_DEPOSITED: [u8; 32] =
    hex!("9ebc87034089ff77fb6762f82e2dd4ee9b6d444420098beaee21c64f930d93ad");
/// `Loan(address indexed owner, address indexed to, uint256 indexed loanId, LoanData data)`
const LOAN: [u8; 32] = hex!("4cc7f6c42ec84b62c3057f7f9ed115f8aaa209b70cd7bdcd3adc058c5577c76a");
/// `LoanTickMoved(address indexed owner, uint256 indexed loanId, address indexed caller,
/// LoanTickMovedData data)`
const LOAN_TICK_MOVED: [u8; 32] =
    hex!("e77b445d07825d0f3788917f7b407cbcac7d5e66a8b53a2a2b86c82978fb7f9b");

/// The tick a log of the pair names, if it is one of the four events.
pub fn tick_of_log(log: &Log) -> Option<i32> {
    let topic = |i: usize| log.topics.get(i).map(Vec::as_slice);
    // the events' structs are static: their fields are words of the data
    let data_word = |i: usize| log.data.get(32 * i..32 * (i + 1));
    let topic0: [u8; 32] = topic(0)?.try_into().ok()?;
    // an `int24` topic ends with its tick, a `TickId` starts with it
    let tick = match topic0 {
        LIQUIDITY_DEPOSITED => topic(2)?.get(29..)?,
        // data.bucketTickId, data.tickId, data.toTickId
        ORDER_PLACED => &data_word(2)?[..3],
        LOAN => &data_word(1)?[..3],
        LOAN_TICK_MOVED => &data_word(2)?[..3],
        _ => return None,
    };
    let [a, b, c] = tick.try_into().ok()?;
    Some(i32::from_be_bytes([a, b, c, 0]) >> 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::keccak;

    /// The topics are the keccak of the events' signatures in the ABI of the deployed
    /// implementation `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7`.
    #[test]
    fn test_topics_match_the_signatures() {
        for (signature, topic0) in [
            ("OrderPlaced(address,uint256,(bool,bool,uint256,uint256,uint128,uint256,uint256,uint256,uint256,uint128,uint128,uint256,uint256,uint256,uint256,uint256,uint256,uint256,uint256))", ORDER_PLACED),
            ("LiquidityDeposited(address,int24,uint128,uint128,uint128,uint128,uint64,uint128,uint128,uint128)", LIQUIDITY_DEPOSITED),
            ("Loan(address,address,uint256,(bool,uint256,uint128,uint128,bool,uint128,uint128,uint256,uint128))", LOAN),
            ("LoanTickMoved(address,uint256,address,(bool,uint256,uint256,uint128,uint128))", LOAN_TICK_MOVED),
        ] {
            assert_eq!(keccak(signature.as_bytes()), topic0, "{signature}");
        }
    }

    /// The word whose last byte is `i`, its first three `tick`.
    fn tick_id(tick: [u8; 3], i: u8) -> [u8; 32] {
        let mut word = [i; 32];
        word[..3].copy_from_slice(&tick);
        word
    }

    #[test]
    fn test_reads_the_tick_of_each_event() {
        let data = [[1, 0, 1], [0, 0, 7], [0xff, 0xff, 0xcf]].map(|tick| tick_id(tick, 9));
        let data = data.concat();
        let mut topics = vec![vec![0; 32]; 3];
        topics[2][29..].copy_from_slice(&[0xff, 0xff, 0xce]);
        for (topic0, tick) in [
            (ORDER_PLACED, Some(-49)),
            (LIQUIDITY_DEPOSITED, Some(-50)),
            (LOAN, Some(7)),
            (LOAN_TICK_MOVED, Some(-49)),
            ([0; 32], None),
        ] {
            topics[0] = topic0.to_vec();
            let log = Log { topics: topics.clone(), data: data.clone(), ..Default::default() };
            assert_eq!(tick_of_log(&log), tick);
        }
        assert_eq!(tick_of_log(&Log::default()), None);
    }
}
