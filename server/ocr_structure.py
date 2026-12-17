"""PP-StructureV3 for QuickNote: the layout of a page, its tables and its formulas, on top of the
text. Installed on demand by the native app, with its own Python, into the profile folder.

Prints one JSON object on its last line, in the shape ocr_paddle.py gives: pages of text with the
boxes of their lines. `--prepare` only brings the models, once, at installation.
"""

import argparse
import contextlib
import html
import html.parser
import importlib.util
import io
import json
import os
import sys
import time
from pathlib import Path

os.environ.setdefault("PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK", "True")
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8")

ENGINE = "pp-structure"
# The latin recognizer: the default one of PP-StructureV3 mangles French accents.
RECOGNITION_MODEL = "latin_PP-OCRv5_mobile_rec"
DETECTION_MODEL = "PP-OCRv5_server_det"
SKIPPED_LABELS = {"image", "chart", "seal", "header_image", "footer_image", "figure", "number"}
FORMULA_LABELS = {"formula", "display_formula", "inline_formula"}
TITLE_LABELS = {"doc_title", "paragraph_title"}


class StructureError(Exception):
    def __init__(self, message, code="OCR_ENGINE_FAILED"):
        super().__init__(message)
        self.code = code


def paddle_helpers():
    """The page rendering of the other Paddle script, the same for both engines."""
    location = Path(__file__).with_name("ocr_paddle.py")
    spec = importlib.util.spec_from_file_location("quicknote_ocr_paddle", location)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def create_pipeline():
    with contextlib.redirect_stdout(io.StringIO()):
        from paddleocr import PPStructureV3

        return PPStructureV3(
            text_detection_model_name=DETECTION_MODEL,
            text_recognition_model_name=RECOGNITION_MODEL,
            use_doc_orientation_classify=True,
            use_doc_unwarping=False,
            use_textline_orientation=True,
            use_table_recognition=True,
            use_formula_recognition=True,
            use_seal_recognition=False,
            use_chart_recognition=False,
            # Measured on three pages: about 0.4 GiB less at its peak (4.7 GiB instead of 5.1),
            # in the same time. Without MKL-DNN it is slower and takes far more.
            mkldnn_cache_capacity=1,
            cpu_threads=4,
        )


class TableReader(html.parser.HTMLParser):
    """The rows of an HTML table, cell by cell."""

    def __init__(self):
        super().__init__()
        self.rows = []
        self.cell = None

    def handle_starttag(self, tag, attrs):
        if tag == "tr":
            self.rows.append([])
        elif tag in ("td", "th"):
            self.cell = []

    def handle_endtag(self, tag):
        if tag in ("td", "th") and self.cell is not None:
            if not self.rows:
                self.rows.append([])
            self.rows[-1].append(" ".join("".join(self.cell).split()))
            self.cell = None

    def handle_data(self, data):
        if self.cell is not None:
            self.cell.append(data)


def table_text(content):
    """An HTML table as a Markdown one, which the courses already show."""
    reader = TableReader()
    reader.feed(str(content or ""))
    rows = [row for row in reader.rows if any(cell for cell in row)]
    if not rows:
        return html.unescape(str(content or "")).strip()
    width = max(len(row) for row in rows)
    cells = lambda row: [cell.replace("|", "\\|") for cell in row] + [""] * (width - len(row))
    lines = ["| " + " | ".join(cells(rows[0])) + " |", "|" + " --- |" * width]
    lines.extend("| " + " | ".join(cells(row)) + " |" for row in rows[1:])
    return "\n".join(lines)


def block_text(block):
    label = str(block.get("block_label") or "text")
    content = str(block.get("block_content") or "").strip()
    if not content or label in SKIPPED_LABELS:
        return ""
    if label == "table":
        return table_text(content)
    if label in FORMULA_LABELS:
        formula = content.strip("$ \n")
        return f"$${formula}$$" if formula else ""
    if label in TITLE_LABELS:
        return " ".join(content.split())
    return content


def quarter_turn(value):
    try:
        return int(round(float(value) / 90)) * 90 % 360
    except (TypeError, ValueError):
        return 0


def read_page(pipeline, image_path, page_number):
    from PIL import Image

    results = list(pipeline.predict(str(image_path)))
    if not results:
        raise StructureError("PP-StructureV3 returned nothing.")
    res = results[0].json.get("res", {})
    parts = [block_text(block) for block in res.get("parsing_res_list") or []]
    text = "\n\n".join(part for part in parts if part).strip()
    lines = res.get("overall_ocr_res") or {}
    texts = lines.get("rec_texts") or []
    scores = lines.get("rec_scores") or []
    boxes = lines.get("rec_boxes") or []
    blocks = []
    for index, line in enumerate(texts):
        line = str(line or "").strip()
        if not line:
            continue
        box = boxes[index] if index < len(boxes) else None
        score = scores[index] if index < len(scores) else None
        blocks.append({
            "text": line,
            "score": round(float(score), 4) if score is not None else None,
            "box": [round(float(value)) for value in box] if box is not None and len(box) == 4 else None,
        })
    found = [block["score"] for block in blocks if isinstance(block["score"], float)]
    rotation = quarter_turn((res.get("doc_preprocessor_res") or {}).get("angle"))
    with Image.open(image_path) as image:
        width, height = image.size
    if rotation in (90, 270):
        width, height = height, width
    return {
        "pageNumber": page_number,
        "text": text,
        "blocks": blocks,
        "confidence": round(sum(found) / len(found), 4) if found else None,
        "engine": ENGINE,
        "extractionMethod": ENGINE,
        "layoutType": "structured",
        "imageWidth": width,
        "imageHeight": height,
        "rotation": rotation,
        "orientationSource": "pp-structure-orientation" if rotation else "source",
        "imagePath": str(image_path),
    }


def run(file_path, work_dir, selected_pages):
    helpers = paddle_helpers()
    started = time.monotonic()
    pipeline = create_pipeline()
    pages = []
    page_count, truncated = 1, False
    if file_path.suffix.lower() == ".pdf":
        rendered, page_count, truncated = helpers.render_pdf_pages(file_path, work_dir, selected_pages)
        for page in rendered:
            pages.append(read_page(pipeline, page["variants"]["normalized"], page["pageNumber"]))
    else:
        variants = helpers.prepare_variants(file_path, work_dir, "image")
        pages.append(read_page(pipeline, variants["normalized"], 1))
    text = "\n\n".join(page["text"] for page in pages if page["text"]).strip()
    return {
        "ok": bool(text),
        "code": None if text else "OCR_NO_USABLE_TEXT",
        "engine": ENGINE,
        "offline": True,
        "text": text,
        "pages": pages,
        "pageCount": page_count,
        "truncated": truncated,
        "durationMs": round((time.monotonic() - started) * 1000),
    }


def prepare():
    """Brings every model once, reading a small page made here: nothing is fetched afterwards."""
    from PIL import Image, ImageDraw

    pipeline = create_pipeline()
    folder = Path(os.environ.get("TEMP") or ".") / f"quicknote-pp-structure-{os.getpid()}"
    folder.mkdir(parents=True, exist_ok=True)
    sample = folder / "page.png"
    image = Image.new("RGB", (900, 400), "white")
    ImageDraw.Draw(image).text((40, 40), "QuickNote PP-StructureV3", fill="black")
    image.save(sample)
    try:
        list(pipeline.predict(str(sample)))
    finally:
        sample.unlink(missing_ok=True)
        with contextlib.suppress(OSError):
            folder.rmdir()
    return {"ok": True, "engine": ENGINE}


def main():
    parser = argparse.ArgumentParser(description="QuickNote PP-StructureV3 bridge")
    parser.add_argument("file", nargs="?")
    parser.add_argument("--prepare", action="store_true")
    parser.add_argument("--work-dir")
    parser.add_argument("--pages", default="")
    arguments = parser.parse_args()
    try:
        if arguments.prepare:
            payload = prepare()
        else:
            if not arguments.file:
                raise StructureError("No file to read.", "OCR_INVALID_REQUEST")
            file_path = Path(arguments.file).resolve()
            if not file_path.is_file():
                raise StructureError("The file to read is missing.", "FILE_MISSING")
            selected = {
                int(value)
                for value in str(arguments.pages or "").split(",")
                if value.strip().isdigit() and int(value) > 0
            }
            work_dir = Path(arguments.work_dir) if arguments.work_dir else None
            if work_dir is None:
                import tempfile

                with tempfile.TemporaryDirectory(prefix="quicknote-structure-") as folder:
                    payload = run(file_path, Path(folder), selected)
                    for page in payload["pages"]:
                        page.pop("imagePath", None)
            else:
                work_dir.mkdir(parents=True, exist_ok=True)
                payload = run(file_path, work_dir, selected)
    except StructureError as error:
        payload = {"ok": False, "engine": ENGINE, "code": error.code, "error": str(error), "pages": []}
    except Exception as error:  # noqa: BLE001 - the server gets a code, whatever broke
        payload = {"ok": False, "engine": ENGINE, "code": "OCR_ENGINE_FAILED", "error": str(error), "pages": []}
    print(json.dumps(payload, ensure_ascii=False))


if __name__ == "__main__":
    main()
