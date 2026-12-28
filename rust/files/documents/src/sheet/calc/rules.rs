//! Where Excel and LibreOffice differ and Microsoft says what Excel does. The
//! result is Excel's, and the rule is noted beside it. Where Microsoft doesn't
//! say, the result can't be told.

/// `TRUE&"a"` is `TRUEa`: "When text is expected, Excel converts numbers and
/// logical values such as TRUE and FALSE to text." LibreOffice writes 1.
/// <https://support.microsoft.com/en-us/office/48be406d-4975-4d31-b2b8-7af9e0e2878a>
pub(crate) const WORD: &str = "TRUE and FALSE are words where text is expected";

/// "If an argument is an array or reference, only numbers in that array or
/// reference are counted. Empty cells, logical values, text \[...\] are not
/// counted", as the pages of COUNT, SUM, MAX, MIN, PRODUCT, MEDIAN and others
/// have it; `ISNUMBER` converts nothing, and `SUMPRODUCT` "treats non-numeric
/// array entries as if they were zeros". To LibreOffice they are 1 and 0.
/// <https://support.microsoft.com/en-us/office/a59cd7fc-b623-4d93-87a4-d23bf411294c>
/// <https://learn.microsoft.com/en-us/office/vba/api/excel.worksheetfunction.sum>
/// <https://support.microsoft.com/en-us/office/0f2d7971-6019-40a0-a171-f2d869135665>
/// <https://support.microsoft.com/en-us/office/16753e75-9f68-4874-94ac-4d2145a2fd2e>
pub(crate) const NO_NUMBER: &str = "TRUE and FALSE in cells aren't numbers";

/// "When a formula expects a number, Excel converts text if it is in a format
/// that would usually be accepted for a number", and "text representations of
/// numbers that you type directly into the list of arguments are counted".
/// LibreOffice takes only whole numbers, and none at all among those to add up.
/// <https://support.microsoft.com/en-us/office/48be406d-4975-4d31-b2b8-7af9e0e2878a>
/// <https://learn.microsoft.com/en-us/office/vba/api/excel.worksheetfunction.sum>
pub(crate) const NUMERAL: &str = "text that is a number counts as one";

/// Only the order in a sorted range is documented, not what `TRUE=1` or `1<TRUE`
/// gives, nor which cells a condition or an exact lookup then finds.
pub(crate) const UNTOLD: &str = "programs differ on TRUE and FALSE beside other values";
