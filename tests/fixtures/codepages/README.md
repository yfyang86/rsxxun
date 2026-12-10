# Code page tables

`CP932.TXT`, `CP936.TXT`, `CP949.TXT`, `CP950.TXT`: Microsoft's mapping of
each byte sequence of the Japanese, Simplified Chinese, Korean and
Traditional Chinese Windows code pages to Unicode, as published at
<https://www.unicode.org/Public/MAPPINGS/VENDORS/MICSFT/WINDOWS/>
(fetched 2026-12-01, unmodified). They are the reference for what a
legacy Office file means by its bytes; `tests/codepages.rs` decodes every
entry with the decoders the readers use.

Unicode data files; see <https://www.unicode.org/license.txt> for the
terms under which they are distributed.
