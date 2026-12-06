// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
pragma solidity ^0.8.26;

import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";
import {
    SafeERC20
} from "@openzeppelin/contracts/token/ERC20/utils/SafeERC20.sol";
import {Constants} from "../Constants.sol";
import {TestUtils} from "../TestUtils.sol";
import {TychoRouterTestSetup} from "../TychoRouterTestSetup.sol";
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

contract UniPoolV3ExecutorTest is Constants, TestUtils {
    using SafeERC20 for IERC20;

    /// USDC/USDT, token0 USDC.
    address internal constant PAIR = 0x61E35fAbdd47d136d8684Aa7886C435979C5a5f9;

    UniPoolV3ExecutorExposed internal executor;

    function setUp() public {
        vm.createSelectFork(vm.rpcUrl("ethereum"), 26542967);
        executor = new UniPoolV3ExecutorExposed(
            executorDeploymentArgs("ethereum", "unipool_v3")[0]
        );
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

    /// The swap data the Rust encoder writes (`swap_encoder/unipool_v3.rs`) decodes to what it
    /// encoded: the pair, the direction and the big-endian hint.
    function testDecodeIntegration() public view {
        (address pair, bool isToken0Out, uint16 kStar) = executor.decodeData(
            loadCallDataFromFile("test_encode_unipool_v3_token0_out")
        );
        assertEq(pair, PAIR);
        assertTrue(isToken0Out);
        assertEq(kStar, 0);

        (pair, isToken0Out, kStar) = executor.decodeData(
            loadCallDataFromFile("test_encode_unipool_v3_token1_out_with_hint")
        );
        assertEq(pair, PAIR);
        assertFalse(isToken0Out);
        assertEq(kStar, 0x0103);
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

    /// Swaps as the router does after `ProtocolWillDebit`: the executor holds the input and has
    /// approved the pair, which pulls it. `expected` is the output of an eth_call of the same
    /// `swapWithHint` on the same block.
    function _checkSwap(
        address tokenIn,
        address tokenOut,
        uint256 amountIn,
        uint16 kStar,
        uint256 expected
    ) internal {
        bool isToken0Out = tokenOut == USDC_ADDR;
        deal(tokenIn, address(executor), amountIn);
        vm.prank(address(executor));
        IERC20(tokenIn).forceApprove(PAIR, amountIn);
        vm.expectCall(
            PAIR,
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
        executor.swap(amountIn, abi.encodePacked(PAIR, isToken0Out, kStar), BOB);
        assertEq(IERC20(tokenOut).balanceOf(BOB), expected);
        assertEq(IERC20(tokenIn).balanceOf(address(executor)), 0);
    }

    function testSwapUsdcForUsdt() public {
        _checkSwap(USDC_ADDR, USDT_ADDR, 100_000_000, 0, 100_090_691);
    }

    function testSwapUsdtForUsdcThroughOrders() public {
        _checkSwap(USDT_ADDR, USDC_ADDR, 2_500_000_000, 0, 2_497_613_149);
    }

    /// The hint reaches the pair as given and leaves the output as it is.
    function testSwapUsdtForUsdcThroughOrdersWithHint() public {
        _checkSwap(USDT_ADDR, USDC_ADDR, 2_500_000_000, 1, 2_497_613_149);
    }
}

/// @dev Bob's swaps through the router, with the executor config/executor_deployments.json deploys
/// on the test's chain, placed where config/test_executor_addresses.json names it for the calldata
/// the Rust encoder writes.
abstract contract TychoRouterForUniPoolV3TestBase is TychoRouterTestSetup {
    using SafeERC20 for IERC20;

    address internal executorAddr;

    function setUp() public override {
        super.setUp();
        string memory chain = getChain();
        executorAddr = testExecutorAddress(chain, "unipool_v3");
        deployExecutorAt(
            "UniPoolV3Executor.sol:UniPoolV3Executor",
            abi.encode(executorDeploymentArgs(chain, "unipool_v3")[0]),
            executorAddr
        );
    }

    function _checkRoute(
        string memory name,
        address tokenIn,
        address tokenOut,
        uint256 amountIn,
        uint256 expected
    ) internal {
        deal(tokenIn, BOB, amountIn);
        vm.startPrank(BOB);
        IERC20(tokenIn).forceApprove(tychoRouterAddr, amountIn);
        (bool success, bytes memory result) =
            tychoRouterAddr.call(loadCallDataFromFile(name));
        vm.stopPrank();

        assertTrue(success, "Call Failed");
        assertEq(abi.decode(result, (uint256)), expected);
        assertEq(IERC20(tokenOut).balanceOf(BOB), expected);
        assertEq(IERC20(tokenIn).balanceOf(tychoRouterAddr), 0);
        assertEq(IERC20(tokenOut).balanceOf(tychoRouterAddr), 0);
    }
}

contract TychoRouterForUniPoolV3Test is TychoRouterForUniPoolV3TestBase {
    function getChain() public pure override returns (string memory) {
        return "ethereum";
    }

    function getForkBlock() public pure override returns (uint256) {
        return 26542967;
    }

    function testSingleEncodingStrategyUniPoolV3() public {
        _checkRoute(
            "test_single_encoding_strategy_unipool_v3",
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
    function getChain() public pure override returns (string memory) {
        return "arbitrum";
    }

    function getForkBlock() public pure override returns (uint256) {
        return 529476092;
    }

    function testSequentialEncodingStrategyUniPoolV3() public {
        _checkRoute(
            "test_sequential_encoding_strategy_unipool_v3_arbitrum",
            0xFd086bC7CD5C481DCC9C85ebE478A1C0b69FCbb9, // USD₮0
            0xE7E7E741C23a4767831A56A8C99F522c5aC1E7E7, // EV
            1_000_000,
            6_442_954_842_767_087_985_551
        );
    }
}
