# Dart in the code map

- `dit code` maps Dart (and so Flutter). `package:<name>/x.dart` resolves into `lib/x.dart`
  for the workspace's own package — the name read from `pubspec.yaml` — while other
  packages and `dart:` are external; everything else is relative to the importing file.
- A `part` and its owner are one library, linked both ways, so generated and json files
  stay attached to the class they belong to; an `export` is a re-export, followed like a
  barrel. Symbols are the top-level declarations, private under Dart's leading underscore.
- The codegen suffixes — `.g.dart`, `.freezed.dart`, `.config.dart`, `.mocks.dart` — mark
  a file generated beside any header or configured glob.
- Index and extractor formats changed: existing indexes rebuild on first refresh.
