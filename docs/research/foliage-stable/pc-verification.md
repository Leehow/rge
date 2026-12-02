# Slice A: leehowpc verification

Tested commit: `4f909c82cba96d6f33e5f16a371782fed0e63c93`; source tree: `531a2af9c93f5094fb29e7fa0d232fcc864052c8`. All five desk results and LPC records identify the same commit and exit 0. The jobs used `dev-opt` on leehowpc (Windows 11, RTX 5080 driver 621.40); the GPU jobs used DX12.

| Request | LPC job ID | Recorded command | Observed result |
| --- | --- | --- | --- |
| 001 | `20261128-194955-34622-integ-foliage-stable-b0a656` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | Cargo finished in 1m 41s; build passed. |
| 002 | `20261128-194954-34577-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-render --profile dev-opt --lib` | 77 passed, 0 failed in 1.40s; includes mip coverage, independent flags, cache-key round-trip and hot/cold source parity with Naga validation. |
| 003 | `20261128-194955-34606-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-client --profile dev-opt --lib foliage_coverage` | 2 passed, 0 failed, 1 ignored, 143 filtered out. The ignored GPU case ran separately in 005. |
| 004 | `20261128-194955-34610-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-render --profile dev-opt --features gpu-tests,shader-hot --test impostor_gpu foliage_coverage -- --nocapture` | 2 passed, 0 failed, 2 filtered out in 80.91s. The GPU readback checked 3,075 mask cases (1,025 weights × 1/4/8 slots); 8 slots were arithmetic only. Hot-edited mesh and impostor captures matched the startup-overlay capture exactly in the 4× test fixture. |
| 005 | `20261128-194954-34576-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-client --profile dev-opt --lib foliage_coverage_resident_rebuilds_a_b_a -- --ignored --nocapture` | 1 passed, 0 failed, 145 filtered out in 74.08s. Changing the stable-mask flag recreated the renderer; repeating the same options reused its device. |

The desk corrected the initial false `STALLED` classification; the original five submissions finished without resubmission. Durations above are Cargo build or harness times, not queue-inclusive performance measurements.

## Evidence hashes (SHA-256)

The desk retains each request's result, stage transcript and LPC record under the request number/job ID above.

| Request | Result JSON | Stage transcript | LPC record |
| --- | --- | --- | --- |
| 001 | `69b690b36fc0d4f800d8b42317867e6e52df2c8424d0d23cbdc36de2f6e9964f` | `bb9db5009db93acd27ddbacccb918a04b03b5a52d62267bea3a1ba7645bae7c3` | `b7ae943875c04969ae8ed106180e0a9bf5ff030ca7892e86e700b348f76df989` |
| 002 | `9878fe2cc0956eea6092674acf1737dcd9443a52f756391f9da6585f8ed46e6f` | `9f9076e4e474397a82f6c711e0264f3071242a51f91bf1ab3c5b8d5e097dd4d6` | `9948bd7d334bb56f527644fd67763c2675ea09269bb32c42d6713536179352c1` |
| 003 | `36f9610a25f5f5f39f6b42627fabfc37ccc844acb2a184bec54168405626cc5b` | `1a4f04fe61d10c2c26e8aceadfb17f37857ccac79b6cc8dc7c189fd41c07f649` | `46114da4053fe02fe47838474691637810425dff8f05e5cc524cd1595c6bd206` |
| 004 | `6bb5613ded80b9dc41ab10442f9b3e8b82aa9b3bc4a718acb4dd32583ad36ac9` | `cdb1657f5ecf5ff3eaa443a1745c81d0905af209104263a68a7eea149613c9c2` | `0c3c9973f32cbf04f5fc5ef12a14f09e5fabc6eaa13c561d065f1b9d78474a98` |
| 005 | `7c5b78d624b99880144066a4ba4cb76fbfe508aebd2591e285bad89c4923a610` | `2de5d2d34d6b82ddd3f83070a61ef7c539be04b474fafa341e2e21ff422faf2e` | `a0557a27ec46293ab3af032cbeb85c55f76bc34e2f07995897556f363f519f71` |

## Not yet verified

The GPU tests compare readbacks in memory; these five results do not provide image files for review. The desk-owned same-host, pack-free DX12 release eight-camera comparison, with both foliage flags OFF, remains a separate desk-owned gate. The hot/cold fixture result is not the OFF pixel gate or a visual review. Vulkan runtime cache reuse and platform release qualification were not run.

## Resident round-trip follow-up (006–009)

Tested commit: `e7deb808d8309f872a7b78d21c592fad3033011c`; source tree: `318951c3f32b171ef03ac9b29a17ae0bfc4399c8`. Jobs ran on leehowpc (Windows 11, dev-opt; GPU jobs DX12, RTX 5080 driver 621.40).

| Request | LPC job ID | Recorded command | Observed result |
| --- | --- | --- | --- |
| 006 | `20261128-224654-97283-integ-foliage-stable-b0a656` | `cargo build --locked -p agf-client -p agf-cli --profile dev-opt` | Cargo finished in 1m 42s; build passed. |
| 007 | `20261128-224654-96777-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-client --profile dev-opt --lib foliage_coverage_resident_roundtrip -- --ignored --nocapture` | 2 passed, 0 failed, 146 filtered out in 234.40s. |
| 008 | `20261128-224654-96776-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-render --profile dev-opt --lib mips -- --nocapture` | 5 passed, 0 failed, 72 filtered out in 0.00s. Logged per-view coverage agreed to five decimal places at the four reported mip sizes (24, 12, 6, 3 px). |
| 009 | `20261128-224654-97218-integ-foliage-stable-b0a656` | `cargo test --offline --locked -p agf-render --profile dev-opt --features gpu-tests,shader-hot --test impostor_gpu foliage_coverage -- --nocapture` | 2 passed, 0 failed, 2 filtered out in 42.71s. GPU readback covered 3,075 mask cases; 8 slots were arithmetic only. The edited hot shaders matched the startup-overlay capture in the 4× fixture. |

In 007, both the combined stable-mask + mip toggle and the mip-only toggle matched the independent cold OFF session byte-for-byte on the first and final OFF captures. The no-foliage controls differed. The mip-only path allocated a new atlas at each toggle (8 → 6 → 8 levels) and reused the 6-level texture on repeated ON. The common OFF readback hashes were:

| MSAA | RGBA SHA-256 |
| --- | --- |
| 1× | `9e45dc3da6d605134e385b76057bd5cf03e8c53ff8549cdda290f00faec5b058` |
| 4× | `e743f7b2a117114a7726993459a528c78fba9b0292b53b2a3b5257bc25d58673` |

| Request | Result JSON SHA-256 | Stage transcript SHA-256 | LPC record SHA-256 |
| --- | --- | --- | --- |
| 006 | `351c75cb66b52243f547f7c0b7f988f47fcd14f251018bd21435c1439f71b0a0` | `8c6ca5e7903f7893cd305b33a806b26b00c46d041defe39002a2f9141f1c6263` | `a718c64c4e45fb459da3e39a4d6a28012eeed02f7927cb65d427b5327854bc29` |
| 007 | `049af5f6689603d1566c15c88a947d2b5f71a949fe57d99e904c3d7be45ca0fd` | `8864546fb3d7b39adb64954e4606dc40ef2be60cb7a4239eb1b5ff1c26d84bff` | `5ae8e02b39d06b7c5c27eb623edafd07ba7513e534a7515577f07d59d89da7be` |
| 008 | `2c85bb07bfc10a1d49a2c30eab167618e80acbb59952c14ee02a9f21f3c4342c` | `74b34a0e7a0d61e642178e7cad6648270b47d9a07435ceff8f1c74cfb1abc629` | `dbb282cc37667d1f6ba6dddba963a4d641019de65e5fddfba2e1b16637d0d2ab` |
| 009 | `18328ee74ebb2da3d1d52306baa1c38153ba2af4322ce73480799c3d4765b4c7` | `991b61c3e0ec284f5aa265c2b8965116d3c81e3c177da31a8f6bd841c77a9ba7` | `2399325127995e1d7ec562aebbc5b412799632569da6e8b1f9f9bf6b5ac0fdba` |

The job receipts list no review image outputs. These are targeted, same-commit fixture checks; the desk-owned same-host pack-free DX12 release eight-camera OFF comparison against the integration base remains pending. No Vulkan run or integration acceptance is inferred.
