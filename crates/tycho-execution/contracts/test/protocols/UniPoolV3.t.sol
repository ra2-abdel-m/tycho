// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
pragma solidity ^0.8.26;

import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {Constants} from "../Constants.sol";
import {TestUtils} from "../TestUtils.sol";
import {TychoRouterTestSetup} from "../TychoRouterTestSetup.sol";
import {
    ClientFeeParams,
    TychoRouter__NegativeSlippage
} from "@src/TychoRouterV3.sol";
import {TransferManager} from "@src/TransferManager.sol";
import {
    IUniPoolV3Pair,
    UniPoolV3Executor,
    UniPoolV3Executor__InvalidDataLength,
    UniPoolV3Executor__InvalidPair,
    UniPoolV3Executor__ZeroFactory
} from "@src/executors/UniPoolV3Executor.sol";

contract UniPoolV3ExecutorExposed is UniPoolV3Executor {
    constructor(address factory_) UniPoolV3Executor(factory_) {}

    function decodeData(bytes calldata data)
        external
        pure
        returns (address pair, bool isToken0Out, uint16 kStar)
    {
        return _decodeData(data);
    }
}

/// @dev Swaps through the executor on the deployed pairs, each expected output pinned from an
/// eth_call of the same `swapWithHint` on the same block (a swapper funded by state override),
/// and checked again against the pair called directly on the fork.
abstract contract UniPoolV3ExecutorTestBase is Constants, TestUtils {
    /// The factory, at the same address on Ethereum and Arbitrum.
    address internal constant FACTORY =
        0x4bD8A625EcF080Ba815bAeC7107CCc0021A25b85;

    UniPoolV3ExecutorExposed internal executor;

    /// The pair's own output for `amountIn` with hint `kStar`, the pair called directly by this
    /// contract, the state then rolled back.
    function _directSwap(
        address pair,
        address tokenIn,
        bool isToken0Out,
        uint256 amountIn,
        uint16 kStar
    ) internal returns (uint256 amountOut) {
        uint256 snapshot = vm.snapshotState();
        amountOut = _pairSwap(pair, tokenIn, isToken0Out, amountIn, kStar);
        vm.revertToState(snapshot);
    }

    /// The pair's own output for `amountIn` with hint `kStar`, the pair called directly by this
    /// contract, the state kept.
    function _pairSwap(
        address pair,
        address tokenIn,
        bool isToken0Out,
        uint256 amountIn,
        uint16 kStar
    ) internal returns (uint256 amountOut) {
        deal(tokenIn, address(this), amountIn);
        _approve(tokenIn, address(this), pair, amountIn);
        amountOut = IUniPoolV3Pair(pair)
            .swapWithHint(
                IUniPoolV3Pair.SwapParams({
                    amountIn: uint128(amountIn),
                    amountOut: 0,
                    isToken0Out: isToken0Out,
                    to: address(this),
                    callBackData: ""
                }),
                kStar
            );
    }

    /// Swaps through the executor as the router does after `ProtocolWillDebit`: the executor
    /// holds the input and has approved the pair, which pulls it.
    function _executorSwap(
        address pair,
        address tokenIn,
        address tokenOut,
        bool isToken0Out,
        uint256 amountIn,
        uint16 kStar
    ) internal returns (uint256 received) {
        deal(tokenIn, address(executor), amountIn);
        _approve(tokenIn, address(executor), pair, amountIn);
        uint256 before = IERC20(tokenOut).balanceOf(BOB);
        // the hint reaches the pair as given: it changes the gas, not the output
        vm.expectCall(
            pair,
            abi.encodeCall(
                IUniPoolV3Pair.swapWithHint,
                (
                    IUniPoolV3Pair.SwapParams({
                        amountIn: uint128(amountIn),
                        amountOut: 0,
                        isToken0Out: isToken0Out,
                        to: BOB,
                        callBackData: ""
                    }),
                    kStar
                )
            )
        );
        executor.swap(amountIn, abi.encodePacked(pair, isToken0Out, kStar), BOB);
        received = IERC20(tokenOut).balanceOf(BOB) - before;
        assertEq(IERC20(tokenIn).balanceOf(address(executor)), 0);
    }

    /// `approve` without reading a return value: USDT returns none.
    function _approve(
        address token,
        address owner,
        address spender,
        uint256 amount
    ) internal {
        vm.prank(owner);
        (bool ok,) = token.call(
            abi.encodeWithSelector(IERC20.approve.selector, spender, amount)
        );
        assertTrue(ok);
    }

    /// The executor's output equals the pinned eth_call answer and the pair's direct answer,
    /// with and without the hint.
    function _checkSwap(
        address pair,
        bool isToken0Out,
        uint256 amountIn,
        uint16[] memory kStars,
        uint256 expected
    ) internal {
        (address token0, address token1) = IUniPoolV3Pair(pair).getTokens();
        (address tokenIn, address tokenOut) =
            isToken0Out ? (token1, token0) : (token0, token1);
        for (uint256 i = 0; i < kStars.length; i++) {
            uint256 snapshot = vm.snapshotState();
            assertEq(
                _directSwap(pair, tokenIn, isToken0Out, amountIn, kStars[i]),
                expected,
                "direct"
            );
            assertEq(
                _executorSwap(
                    pair, tokenIn, tokenOut, isToken0Out, amountIn, kStars[i]
                ),
                expected,
                "executor"
            );
            vm.revertToState(snapshot);
        }
    }

    function _hints(uint16 a, uint16 b)
        internal
        pure
        returns (uint16[] memory kStars)
    {
        kStars = new uint16[](2);
        kStars[0] = a;
        kStars[1] = b;
    }

    function _hints(uint16 a, uint16 b, uint16 c)
        internal
        pure
        returns (uint16[] memory kStars)
    {
        kStars = new uint16[](3);
        kStars[0] = a;
        kStars[1] = b;
        kStars[2] = c;
    }
}

contract UniPoolV3ExecutorTest is UniPoolV3ExecutorTestBase {
    /// USDC/USDT, token0 USDC.
    address internal constant PAIR = 0x61E35fAbdd47d136d8684Aa7886C435979C5a5f9;

    function setUp() public {
        // the head on 02/12/2026: the pair's state of its last transaction, 26541583
        vm.createSelectFork(vm.rpcUrl("ethereum"), 26542967);
        executor = new UniPoolV3ExecutorExposed(FACTORY);
    }

    function testConstructorRejectsZeroFactory() public {
        vm.expectRevert(UniPoolV3Executor__ZeroFactory.selector);
        new UniPoolV3Executor(address(0));
    }

    function testDecodeData() public view {
        (address pair, bool isToken0Out, uint16 kStar) =
            executor.decodeData(abi.encodePacked(PAIR, true, uint16(0x0102)));
        assertEq(pair, PAIR);
        assertTrue(isToken0Out);
        assertEq(kStar, 0x0102);
    }

    function testDecodeDataInvalidLength() public {
        vm.expectRevert(UniPoolV3Executor__InvalidDataLength.selector);
        executor.decodeData(abi.encodePacked(PAIR, true));
    }

    function testGetTransferDataTakesTheTokensFromThePair() public view {
        (
            TransferManager.TransferType transferType,
            address receiver,
            address tokenIn,
            address tokenOut,
            bool outputToRouter
        ) = executor.getTransferData(abi.encodePacked(PAIR, true, uint16(0)));
        assertEq(
            uint8(transferType),
            uint8(TransferManager.TransferType.ProtocolWillDebit)
        );
        assertEq(receiver, PAIR);
        assertEq(tokenIn, USDT_ADDR);
        assertEq(tokenOut, USDC_ADDR);
        assertFalse(outputToRouter);

        (,, tokenIn, tokenOut,) =
            executor.getTransferData(abi.encodePacked(PAIR, false, uint16(0)));
        assertEq(tokenIn, USDC_ADDR);
        assertEq(tokenOut, USDT_ADDR);
    }

    function testGetTransferDataRejectsANonPair() public {
        vm.expectRevert(
            abi.encodeWithSelector(
                UniPoolV3Executor__InvalidPair.selector, USDC_ADDR
            )
        );
        executor.getTransferData(abi.encodePacked(USDC_ADDR, true, uint16(0)));
    }

    function testFundsExpectedAddress() public view {
        assertEq(
            executor.fundsExpectedAddress(
                abi.encodePacked(PAIR, true, uint16(0))
            ),
            address(this)
        );
    }

    function testSwapUsdcForUsdt() public {
        _checkSwap(PAIR, false, 100_000_000, _hints(0, 1), 100_090_691);
    }

    function testSwapUsdtForUsdc() public {
        _checkSwap(PAIR, true, 100_000_000, _hints(0, 1), 99_905_795);
    }

    /// Fills a wall: the pair's own plan is 1.
    function testSwapUsdcForUsdtThroughAWall() public {
        _checkSwap(PAIR, false, 2_500_000_000, _hints(0, 1, 2), 2_502_259_013);
    }

    function testSwapUsdtForUsdcThroughAWall() public {
        _checkSwap(PAIR, true, 2_500_000_000, _hints(0, 1, 2), 2_497_613_149);
    }
}

contract UniPoolV3ExecutorArbitrumTest is UniPoolV3ExecutorTestBase {
    /// USD₮0/WETH and EV/WETH, token0 USD₮0 and EV.
    address internal constant USDT0_WETH =
        0xD3c4Fb4C2e5d7B833d1CDD13414bc9Ee8B0e2341;
    address internal constant EV_WETH =
        0x701733B745c5313512331CB5dc42da3db657E625;

    function setUp() public {
        vm.createSelectFork(vm.rpcUrl("arbitrum"), 529476092);
        executor = new UniPoolV3ExecutorExposed(FACTORY);
    }

    function testSwapUsdt0ForWeth() public {
        _checkSwap(
            USDT0_WETH, false, 1_000_000, _hints(0, 1), 577_798_439_171_731
        );
    }

    function testSwapWethForUsdt0() public {
        _checkSwap(USDT0_WETH, true, 100_000_000_000_000, _hints(0, 1), 170_642);
    }

    function testSwapEvForWeth() public {
        _checkSwap(EV_WETH, false, 1_000e18, _hints(0, 1), 89_061_649_144_230);
    }

    function testSwapWethForEv() public {
        _checkSwap(
            EV_WETH,
            true,
            100_000_000_000_000,
            _hints(0, 1),
            1_117_917_182_472_735_497_890
        );
    }
}

/// @dev The same swaps through the router of `TychoRouterTestSetup`, the executor placed where the
/// Rust-encoded calldata (config/test_executor_addresses.json) names it: the router takes the
/// input from the user, approves the pair (`ProtocolWillDebit`), delegatecalls the executor, and the
/// pair pulls the input from the router with `transferFrom` (the router declares no
/// `IUniPoolSwapCallback`). Each output is the pinned one, which the pair also pays when called
/// directly on the fork.
abstract contract TychoRouterForUniPoolV3TestBase is
    UniPoolV3ExecutorTestBase,
    TychoRouterTestSetup
{
    /// @dev Derived from the executor's name, so the deployments the shared setup adds do not
    /// move it.
    address internal constant UNIPOOL_V3_EXECUTOR =
        address(uint160(uint256(keccak256("tycho.test.UniPoolV3Executor"))));

    function setUp() public virtual override {
        super.setUp();
        // registers before the fork's time and returns to it, the time the outputs were pinned at
        deployExecutorAt(
            "UniPoolV3Executor.sol:UniPoolV3Executor",
            abi.encode(FACTORY),
            UNIPOOL_V3_EXECUTOR
        );
    }

    /// Bob's single swap, its swap data built here.
    function _routerSwap(
        address pair,
        bool isToken0Out,
        uint256 amountIn,
        uint16 kStar,
        uint256 expected
    ) internal {
        (address token0, address token1) = IUniPoolV3Pair(pair).getTokens();
        (address tokenIn, address tokenOut) =
            isToken0Out ? (token1, token0) : (token0, token1);
        assertEq(
            _directSwap(pair, tokenIn, isToken0Out, amountIn, kStar),
            expected,
            "direct"
        );
        deal(tokenIn, BOB, amountIn);
        _approve(tokenIn, BOB, tychoRouterAddr, amountIn);
        uint256 before = IERC20(tokenOut).balanceOf(BOB);
        vm.prank(BOB);
        uint256 amountOut = tychoRouter.singleSwap(
            amountIn,
            tokenIn,
            tokenOut,
            expected,
            expected,
            BOB,
            noClientFee(),
            encodeSingleSwap(
                UNIPOOL_V3_EXECUTOR, abi.encodePacked(pair, isToken0Out, kStar)
            )
        );
        _assertSettled(pair, tokenIn, tokenOut, before, amountOut, expected);
    }

    /// Bob's swap through the Rust-encoded calldata `name`, which sells `amountIn` of `tokenIn`
    /// for `tokenOut`, `pair` being the route's last pool.
    function _encodedSwap(
        string memory name,
        address pair,
        address tokenIn,
        address tokenOut,
        uint256 amountIn,
        uint256 expected
    ) internal {
        deal(tokenIn, BOB, amountIn);
        _approve(tokenIn, BOB, tychoRouterAddr, amountIn);
        uint256 before = IERC20(tokenOut).balanceOf(BOB);
        vm.prank(BOB);
        (bool success, bytes memory result) =
            tychoRouterAddr.call(loadCallDataFromFile(name));
        assertTrue(success, "Rust-encoded UniPool V3 swap failed");
        _assertSettled(
            pair,
            tokenIn,
            tokenOut,
            before,
            abi.decode(result, (uint256)),
            expected
        );
    }

    /// Bob received `expected`, as the router reports, and the router keeps none of the input or
    /// the output, and no allowance to `pair`.
    function _assertSettled(
        address pair,
        address tokenIn,
        address tokenOut,
        uint256 before,
        uint256 amountOut,
        uint256 expected
    ) internal view {
        assertEq(amountOut, expected, "returned");
        assertEq(IERC20(tokenOut).balanceOf(BOB) - before, expected, "received");
        assertEq(IERC20(tokenIn).balanceOf(tychoRouterAddr), 0, "router input");
        assertEq(
            IERC20(tokenOut).balanceOf(tychoRouterAddr), 0, "router output"
        );
        assertEq(
            IERC20(tokenIn).allowance(tychoRouterAddr, pair), 0, "allowance"
        );
    }
}

contract TychoRouterForUniPoolV3Test is TychoRouterForUniPoolV3TestBase {
    address internal constant PAIR = 0x61E35fAbdd47d136d8684Aa7886C435979C5a5f9;
    /// Half the input of a split, as the router's split fraction.
    uint24 internal constant HALF = 0x7fffff;

    /// The head on 02/12/2026: the pair's state of its last transaction, 26541583.
    function getForkBlock() public pure override returns (uint256) {
        return 26542967;
    }

    function testSingleSwapUsdcForUsdt() public {
        _routerSwap(PAIR, false, 100_000_000, 0, 100_090_691);
    }

    function testSingleSwapUsdtForUsdcThroughAWallWithHint() public {
        _routerSwap(PAIR, true, 2_500_000_000, 1, 2_497_613_149);
    }

    function testSingleSwapUsdtForUsdcThroughAWallWithoutHint() public {
        _routerSwap(PAIR, true, 2_500_000_000, 0, 2_497_613_149);
    }

    /// USDC split in two through the pair: the router approves each leg its fraction, the pair
    /// pulls it, and the second leg trades on the state the first one left. The route pays what
    /// the two legs pay called directly in the router's order.
    function testSplitSwapThroughThePairTwice() public {
        uint256 amount = 200_000_007;
        uint256 first = amount * HALF / 0xffffff;
        uint256 snapshot = vm.snapshotState();
        uint256 expected = _pairSwap(PAIR, USDC_ADDR, false, first, 0);
        expected += _pairSwap(PAIR, USDC_ADDR, false, amount - first, 0);
        vm.revertToState(snapshot);
        bytes memory data = abi.encodePacked(PAIR, false, uint16(0));
        bytes[] memory swaps = new bytes[](2);
        swaps[0] = encodeSplitSwap(0, 1, HALF, UNIPOOL_V3_EXECUTOR, data);
        swaps[1] = encodeSplitSwap(0, 1, 0, UNIPOOL_V3_EXECUTOR, data);
        deal(USDC_ADDR, BOB, amount);
        _approve(USDC_ADDR, BOB, tychoRouterAddr, amount);
        uint256 before = IERC20(USDT_ADDR).balanceOf(BOB);

        vm.prank(BOB);
        uint256 received = tychoRouter.splitSwap(
            amount,
            USDC_ADDR,
            USDT_ADDR,
            expected,
            expected,
            2,
            BOB,
            noClientFee(),
            pleEncode(swaps)
        );

        _assertSettled(PAIR, USDC_ADDR, USDT_ADDR, before, received, expected);
    }

    /// A 1% client fee is taken from the pair's output into the fee receiver's vault, and Bob
    /// receives the rest.
    function testClientFee() public {
        uint256 amount = 100_000_000;
        uint256 filled = _directSwap(PAIR, USDC_ADDR, false, amount, 0);
        assertEq(filled, 100_090_691, "direct");
        uint256 fee = filled * 1_000_000 / 100_000_000;
        bytes memory swap = encodeSingleSwap(
            UNIPOOL_V3_EXECUTOR, abi.encodePacked(PAIR, false, uint16(0))
        );
        ClientFeeParams memory feeParams = makeClientFeeParams(
            1_000_000,
            0,
            amount,
            USDC_ADDR,
            USDT_ADDR,
            filled,
            1,
            BOB,
            swap,
            tychoRouterAddr,
            CLIENT_FEE_RECEIVER_PK
        );
        deal(USDC_ADDR, BOB, amount);
        _approve(USDC_ADDR, BOB, tychoRouterAddr, amount);

        vm.prank(BOB);
        uint256 received = tychoRouter.singleSwap(
            amount, USDC_ADDR, USDT_ADDR, filled, 1, BOB, feeParams, swap
        );

        assertEq(received, filled - fee, "returned");
        assertEq(IERC20(USDT_ADDR).balanceOf(BOB), filled - fee, "received");
        assertEq(
            tychoRouter.balanceOf(
                clientFeeReceiver, uint256(uint160(USDT_ADDR))
            ),
            fee,
            "fee"
        );
        assertEq(
            IERC20(USDC_ADDR).allowance(tychoRouterAddr, PAIR), 0, "allowance"
        );
    }

    /// A minimum output one unit above what the pair pays reverts the swap; the minimum equal to
    /// it passes in every `_routerSwap`.
    function testMinAmountOut() public {
        uint256 amount = 100_000_000;
        uint256 filled = _directSwap(PAIR, USDC_ADDR, false, amount, 0);
        deal(USDC_ADDR, BOB, amount);
        _approve(USDC_ADDR, BOB, tychoRouterAddr, amount);

        vm.expectRevert(
            abi.encodeWithSelector(
                TychoRouter__NegativeSlippage.selector, filled, filled + 1
            )
        );
        vm.prank(BOB);
        tychoRouter.singleSwap(
            amount,
            USDC_ADDR,
            USDT_ADDR,
            filled + 1,
            filled + 1,
            BOB,
            noClientFee(),
            encodeSingleSwap(
                UNIPOOL_V3_EXECUTOR, abi.encodePacked(PAIR, false, uint16(0))
            )
        );
    }

    function testSingleEncodingStrategyUniPoolV3() public {
        _encodedSwap(
            "test_single_encoding_strategy_unipool_v3",
            PAIR,
            USDC_ADDR,
            USDT_ADDR,
            100_000_000,
            100_090_691
        );
    }

    function testSingleEncodingStrategyUniPoolV3ThroughAWallWithHint() public {
        _encodedSwap(
            "test_single_encoding_strategy_unipool_v3_wall_with_hint",
            PAIR,
            USDT_ADDR,
            USDC_ADDR,
            2_500_000_000,
            2_497_613_149
        );
    }
}

contract TychoRouterForUniPoolV3ArbitrumTest is
    TychoRouterForUniPoolV3TestBase
{
    address internal constant USDT0_WETH =
        0xD3c4Fb4C2e5d7B833d1CDD13414bc9Ee8B0e2341;
    address internal constant EV_WETH =
        0x701733B745c5313512331CB5dc42da3db657E625;
    address internal constant USDT0 =
        0xFd086bC7CD5C481DCC9C85ebE478A1C0b69FCbb9;
    address internal constant EV = 0xE7E7E741C23a4767831A56A8C99F522c5aC1E7E7;
    /// What EV/WETH pays for the WETH that USD₮0/WETH pays for 1 USD₮0, both called directly.
    uint256 internal constant SEQUENTIAL_EV_OUT = 6_442_954_842_767_087_985_551;

    function getChain() public pure override returns (string memory) {
        return "arbitrum";
    }

    function getForkBlock() public pure override returns (uint256) {
        return 529476092;
    }

    function testSingleSwapUsdt0ForWeth() public {
        _routerSwap(USDT0_WETH, false, 1_000_000, 0, 577_798_439_171_731);
    }

    function testSingleSwapWethForEvWithHint() public {
        _routerSwap(
            EV_WETH, true, 100_000_000_000_000, 1, 1_117_917_182_472_735_497_890
        );
    }

    function testSingleEncodingStrategyUniPoolV3Arbitrum() public {
        _encodedSwap(
            "test_single_encoding_strategy_unipool_v3_arbitrum",
            USDT0_WETH,
            USDT0,
            ARBITRUM_WETH,
            1_000_000,
            577_798_439_171_731
        );
    }

    /// USD₮0 for WETH on USD₮0/WETH, then that WETH for EV on EV/WETH: each pair pays what it pays
    /// that input called directly.
    function testSequentialEncodingStrategyUniPoolV3Arbitrum() public {
        uint256 weth = _directSwap(USDT0_WETH, USDT0, false, 1_000_000, 0);
        assertEq(weth, 577_798_439_171_731, "first hop");
        uint256 ev = _directSwap(EV_WETH, ARBITRUM_WETH, true, weth, 0);
        assertEq(ev, SEQUENTIAL_EV_OUT, "second hop");
        _encodedSwap(
            "test_sequential_encoding_strategy_unipool_v3_arbitrum",
            EV_WETH,
            USDT0,
            EV,
            1_000_000,
            ev
        );
    }
}
