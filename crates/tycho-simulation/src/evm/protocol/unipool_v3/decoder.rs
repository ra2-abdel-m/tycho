use std::collections::HashMap;

use tycho_client::feed::{synchronizer::ComponentWithState, BlockHeader};
use tycho_common::{models::token::Token, Bytes};

use super::{
    attributes::{
        apply, exec_attributes, CELL_ATTRIBUTES, LOAN_ATTRIBUTES, PAIR_ATTRIBUTES, TOKEN_ATTRIBUTES,
    },
    pair::{Block, State, U256},
    state::{simulated_implementation, UniPoolV3State, IMPLEMENTATION_ATTRIBUTE},
};
use crate::protocol::{
    errors::InvalidSnapshotError,
    models::{DecoderContext, TryFromWithBlock},
};

impl TryFromWithBlock<ComponentWithState, BlockHeader> for UniPoolV3State {
    type Error = InvalidSnapshotError;

    /// Decodes a snapshot of a `unipool_v3` pair: every state attribute into [`State`], the
    /// component balances into each side's `balance_of`, the header into `read_at`.
    ///
    /// The package creates every scalar with the pair and each tick's or cell's attributes all
    /// together, so a missing one is a broken snapshot, refused rather than read as zero. A pair
    /// running an implementation `pair` does not simulate is refused too.
    async fn try_from_with_header(
        snapshot: ComponentWithState,
        block: BlockHeader,
        _account_balances: &HashMap<Bytes, HashMap<Bytes, Bytes>>,
        _all_tokens: &HashMap<Bytes, Token>,
        _decoder_context: &DecoderContext,
    ) -> Result<Self, Self::Error> {
        let attributes = &snapshot.state.attributes;
        let implementation: [u8; 20] = attributes
            .get(IMPLEMENTATION_ATTRIBUTE)
            .ok_or_else(|| InvalidSnapshotError::MissingAttribute(IMPLEMENTATION_ATTRIBUTE.into()))?
            .as_ref()
            .try_into()
            .map_err(|_not_20| {
                InvalidSnapshotError::ValueError(format!(
                    "{IMPLEMENTATION_ATTRIBUTE}: expected 20 bytes"
                ))
            })?;
        if implementation != simulated_implementation() {
            return Err(InvalidSnapshotError::ValueError(format!(
                "pair runs implementation 0x{}, the simulator only {}",
                hex::encode(implementation),
                super::pair::IMPLEMENTATION
            )));
        }

        let mut state = State {
            read_at: Block { number: block.number, timestamp: block.timestamp },
            ..Default::default()
        };
        for (name, value) in attributes {
            apply(&mut state, name, value)?;
        }
        require_complete(attributes, &state)?;
        for token in &mut state.token {
            if let Some(balance) = snapshot
                .state
                .balances
                .get(&Bytes::from(token.token_address.to_vec()))
            {
                token.balance_of = U256::try_from_be_slice(balance).ok_or_else(|| {
                    InvalidSnapshotError::ValueError(format!("balance {balance} is not a uint256"))
                })?;
            }
        }
        Ok(UniPoolV3State::new(snapshot.component.id, state, implementation))
    }
}

/// Every scalar is present, and every tick or cell the attributes name carries all its own.
fn require_complete(
    attributes: &HashMap<String, Bytes>,
    state: &State,
) -> Result<(), InvalidSnapshotError> {
    let missing = |name: String| {
        if attributes.contains_key(&name) {
            Ok(())
        } else {
            Err(InvalidSnapshotError::MissingAttribute(name))
        }
    };
    for name in PAIR_ATTRIBUTES {
        missing(name.to_string())?;
    }
    for side in 0..2 {
        for name in TOKEN_ATTRIBUTES {
            missing(format!("token{side}/{name}"))?;
        }
        for tick in state.exec[side]
            .ticks
            .iter()
            .map(|t| t.tick)
        {
            for name in exec_attributes() {
                missing(format!("exec{side}/{tick}/{name}"))?;
            }
        }
        for tick in state.loans[side]
            .ticks
            .iter()
            .map(|t| t.tick)
        {
            for name in LOAN_ATTRIBUTES {
                missing(format!("loans{side}/{tick}/{name}"))?;
            }
        }
    }
    for tick in state.cells.iter().map(|c| c.tick) {
        for name in CELL_ATTRIBUTES {
            missing(format!("cells/{tick}/{name}"))?;
        }
    }
    Ok(())
}
