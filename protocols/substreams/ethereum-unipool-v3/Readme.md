# ethereum-unipool-v3

Substreams package for UniPool V3 pairs. Emits protocol system `unipool_v3` with component type
`unipool_v3_pair`, one component per pair, its id the pair's address.

Two manifests share one wasm binary: the factory and the beacon have the same addresses on both
chains. The manifests differ in their package name (`ethereum_unipool_v3`, `arbitrum_unipool_v3`),
their network (`mainnet`, `arbitrum-one`) and their start block.

| Manifest | Chain | initialBlock | What it is |
| --- | --- | --- | --- |
| `ethereum-unipool-v3.yaml` | Ethereum | 26508261 | the pair beacon's deployment (its `Upgraded`); the factory follows at 26508270 |
| `arbitrum-unipool-v3.yaml` | Arbitrum | 528023507 | the pair beacon's deployment; the factory follows at 528023545 |

## Components

The factory's `PairCreated(token0, token1, pair, tier, salt, totalPairs)` creates a component with
the tokens in the pair's own order, which is the creator's, not sorted by address (USD₮0 is token0
in front of WETH). No static attribute: nothing the simulation reads is immutable outside storage.
Pair creation is gated by the factory's `PAIR_CREATOR_ROLE`.

## State attributes

Every storage field a swap of the pinned implementation reads or writes, under its Solidity name in
snake case, holding its bytes as stored: big-endian at the field's own width, two's complement for a
signed field, one byte for a bool, 20 for an address. This is the state the simulation of a pair
works on, field for field.

| Entity | Attributes |
| --- | --- |
| pair | 58 scalars of `IUniPoolPairCore.Storage` (slots 0 to 20, `lockedLiquidity`, `lpSupply`, `surplusAdvance0/1`); `tickGrid` as `tick_grid/{ln_base,min_tick,max_tick,range_size}` |
| token side `i` | `token{i}/{field}`, the 30 scalars of `TokenStorage` |
| exec tick | `exec{i}/{tick}/populated` (the `execBitmap` bit), then `lent/` and `dead/` each with `version` (8 bytes, 60 bits), `tag` (1 byte) and the 11 raw words of the `ExecBucket` at that version: 27 |
| loan tick | `loans{i}/{tick}/populated` (the `tickBitmap` bit), `version` (29 bytes, the `uint232`), the 6 fields of the `TickData` at that version: 8 |
| cell | `cells/{tick}/{total_shares,generation,idle0,idle1}` |
| `implementation` | the implementation behind the beacon, 20 bytes |
| `paused` | present while `pausedMask` has its `PAUSE_SWAP` bit, which stops every swap entry point |

A tick is in a grid, and has attributes, exactly in these cases: an exec tick when its bit is set,
it is a cell's tick, or a leg or a bucket word at its current version is not zero; a loan tick when
its bit is set or its version or data is not zero; a cell when a word is not zero.
Entering a grid creates all of a tick's attributes, leaving it deletes them.

Not emitted, because no swap reads them:
`orderBatch`, `loanBatch`, `supply0/1`, `nonceBitmap`, `liquidityPosition`, `execScaleAcc`, a
bucket or tick data below its current version, the bitmaps' `mid` and `top` words, the satellites'
addresses. The transient storage a swap leaves to the next swap of its transaction is never
emitted: a transaction ends with it empty.

The ETH USDC/USDT pair holds 1 077 attributes after its last transaction of 04/12/2026.

## How the state is read

`map_pair_txs` takes, per successful transaction and pair, the last value of every pair slot
written in a call that did not revert, and the ticks the pair's logs name. `store_pair_slots` keeps
every pair slot ever written, so `map_protocol_changes` reads the storage before a transaction at its
first ordinal and after it with the transaction's writes on top. The slot table is the compiler's
storage layout (`src/layout.rs`), as code constants.

A mapping slot is a hash: a write cannot be read back to its tick. The package keeps an index of
every tick the pair's logs ever named (`store_tick_index`, three levels of at most 256 entries:
regions `tick >> 16`, shards `tick >> 8`, ticks) and, after each transaction of the pair,
recomputes the slots of every indexed tick (its versions word, both buckets at their current
versions, its version and tick data, its cell, its bitmap words): a tick one of whose slots the
transaction wrote is read before and after, and its attribute changes emitted. The sixteen events
the index reads are listed in `ticks.rs`; a tick's storage becomes nonzero only at an action that
logs one of them (`ticks.rs` names the contract paths).

## Balances

The component balance of each token is the pair's `balanceOf`: the pair reads it in a swap (the
walls' delivery budgets, `UniPoolPairClaim.sol:32-33`). It follows every `Transfer` of the token
from or to the pair, and WETH's `Deposit` and `Withdrawal`, through
`tycho_substreams::balances::extract_balance_deltas_from_tx`. Every transaction of a block is read,
since a plain transfer to the pair moves its `balanceOf` without calling it; the pair lookups are
cached per block.

What would move a balance without such a log, not handled: a token that rebases or charges a fee
on transfer (USDC, USDT, WETH, USD₮0 and EV do neither today); Ethereum USDT's `destroyBlackFunds`,
which empties a blacklisted address without a `Transfer` (USDT then refuses the pair's transfers
too); a transfer to the pair's address before its creation (the pair is created with CREATE2 at a
predictable address). The three pairs indexed so far match their `balanceOf` at every block of their
histories.

## Pauses

`paused` follows the `PAUSE_SWAP` bit of `pausedMask`, the only bit that stops a swap; the whole
mask is also a state attribute. The factory pauses a pair by writing that pair's `pausedMask`
(`UniPoolFactory.pause(flags, pairs)`), so every pause is a storage write the package reads.

## Upgrade boundary

| Dependency | How it is followed | What breaks |
| --- | --- | --- |
| The pairs' implementation (beacon `0xFB48…8560`) | `map_upgrades` reads the beacon's `Upgraded` and sets `implementation` on every pair created before it | the slot table, the field widths and the tick events are those of implementation `0xe9a6…80d7`. A new implementation can move them: the package must be checked against it before release, and the simulation refuses a pair whose `implementation` it does not know |
| The factory (UUPS proxy `0x4bD8…5b85`) | not followed | `PairCreated`'s signature, the CREATE2 deployment of pairs through the beacon |
| The tokens | not followed | see Balances |

## Build

```bash
cd protocols/substreams
(cd ethereum-unipool-v3 && substreams protogen ethereum-unipool-v3.yaml --exclude-paths="sf,google,tycho")
cargo build --package ethereum-unipool-v3 --target wasm32-unknown-unknown --release
cargo test --package ethereum-unipool-v3
cd ethereum-unipool-v3
substreams run ethereum-unipool-v3.yaml map_protocol_changes -e mainnet.eth.streamingfast.io:443 -s 26527061 -t +100
substreams run arbitrum-unipool-v3.yaml map_protocol_changes -e arb-one.streamingfast.io:443 -s 529160823 -t +100
```

`cargo test` replays the three pairs' histories (`tests/fixtures/`, fetched by RPC) through every
module and checks the attributes and balances after each block against the pairs' states read on
chain (`src/replay.rs`).
