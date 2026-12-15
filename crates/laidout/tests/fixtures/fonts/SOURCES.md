# OpenType fixtures

Small test-only subsets of the Noto fonts distributed with cosmic-text 0.19.0.
The fonts retain the original copyright and license records in their name
tables. See [OFL.txt](OFL.txt) for the SIL Open Font License 1.1.

- Noto Sans Regular, copyright 2015-2021 Google LLC. All Rights Reserved.
- Noto Sans Arabic, copyright 2015-2020 Google LLC. All Rights Reserved.
- Noto Sans Hebrew, copyright 2022 The Noto Project Authors (https://github.com/notofonts/hebrew).

Reproduce with HarfBuzz `hb-subset` in the original fonts directory. Write
the output to the corresponding filenames in this directory using
`--output-file`. Keep the default layout features and `--name-IDs='*'`.
For Arabic and Hebrew also apply `--variations="wdth=drop wght=drop"`.

| File | `--unicodes` |
| --- | --- |
| NotoSans-Regular.ttf | 0020-007E,00E9,0300-0301,2013,2026 |
| NotoSansArabic.ttf | 0627,0628,062A,062D,0631,0633,0639,0644,0645,0647,0648,064A,064E |
| NotoSansHebrew.ttf | 05B0,05D0-05EA |

These fixtures are excluded from the published crate. Applications supply
their own fonts.
