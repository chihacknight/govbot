"""Which tool read a text, and its version, for the header of *_extracted.txt.

Recorded so anyone can re-run the extraction with the same tool and check the text.
Texts saved before this have no such lines: for them the tool and version are not recorded.
"""

import platform
from importlib import metadata
from typing import Optional, Tuple

# The package each PDF tool is installed as (pdf_extractor tries them in this order).
PDF_PACKAGES = {"pdfplumber": "pdfplumber", "PyPDF2": "PyPDF2", "PyMuPDF": "PyMuPDF"}


def package_version(name: str) -> str:
    try:
        return f"{name} {metadata.version(name)}"
    except metadata.PackageNotFoundError:
        return f"{name} (version not found)"


def extractor_for(media_type: str, pdf_tool: Optional[str] = None) -> Optional[Tuple[str, str]]:
    """(tool, version) for a text read from this media type; checked in the order text_extraction reads
    them (Word, then XML, then HTML, then PDF). pdf_tool: the PDF tool that returned the text, or "python-docx"
    for a Word file (which may be known only by its link's name). None when no tool is known, e.g. a PDF whose
    tool wasn't given."""
    m = (media_type or "").lower()
    python = f"Python {platform.python_version()}"
    if pdf_tool == "python-docx":  # python-docx parses the file's XML with lxml
        return "python-docx", f"{package_version('python-docx')}, {package_version('lxml')}, {python}"
    if "wordprocessingml" in m:  # a Word media type contains "xml", but ElementTree didn't read it
        return None
    if "xml" in m:
        return "Python xml.etree.ElementTree", python
    if "html" in m:
        return "BeautifulSoup html.parser", f"{package_version('beautifulsoup4')}, {python}"
    if "pdf" in m and pdf_tool in PDF_PACKAGES:
        version = package_version(PDF_PACKAGES[pdf_tool])
        if pdf_tool == "pdfplumber":  # pdfplumber reads the text through pdfminer.six
            version += f", {package_version('pdfminer.six')}"
        return pdf_tool, version
    return None


def header_lines(media_type: str, pdf_tool: Optional[str] = None) -> str:
    """The header lines naming the tool, or "" when it isn't known (then nothing is claimed)."""
    got = extractor_for(media_type, pdf_tool)
    if not got:
        return ""
    return f"Extracted With: {got[0]}\nExtractor Version: {got[1]}\n"
