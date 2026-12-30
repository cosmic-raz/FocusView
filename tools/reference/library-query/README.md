# Original library query ordering

Links the unchanged original query engine, snapshot, entry/album/location models,
options, formats and natural comparer at C#020831ed. No implementation stubs or
rewritten comparison algorithm are used. The .NET8 executable creates lexical
synthetic paths; it opens no media and writes only one explicit new output.

Build with an explicit immutable `ReferenceRoot`, with output under ignored
artifacts. Run `Reference.dll <new-output.json>`. The golden records24 entries
and ten complete orderings (five fields, both directions), including field ties,
case/numeric/Unicode filename ordering and same-name cross-folder path ties.
DateTaken is absent in this fixture, exercising its modified-date fallback.
Other filtering, location, filesystem or persistence behavior is not established
by these ordering projections.
