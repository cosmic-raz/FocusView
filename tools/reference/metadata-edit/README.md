# Original metadata facts

Pinned original:`020831ed3254c1b60ac652f96bedd3c50aab40b0`.

`numeric-golden.rs` records171 original input/culture cases, six numeric labels
each, for1026 answers across three cultures. The independently compiled original
formatter's expected JSON SHA256 is
`67FDFDF8B35735201883461A25966E8A2324B372A32B14BA94E91558B5E5851A`.
The private run/prototype provenance is retained under
`artifacts/m8-release-20261101/metadata-format-candidate-r1/`.

`target-golden.rs` records700 actual original Capture/IsCurrent/later outcomes.
Its expected JSON SHA256 is
`6EF442ECDE9D8AF869933103A4ECF0FC44BDC302E5DCDB79AE87A9C2F5FE39F9`.
The private provenance is in `metadata-target-candidate-r1/readback-r1.json`.
Only the test-only expected-target type name changed when promoting that data.

These generated facts test the GUI-free metadata core. They do not establish
Windows property reading/writing, date parsing/timezone compatibility, editing
controls, source publication/recovery or native acceptance.
