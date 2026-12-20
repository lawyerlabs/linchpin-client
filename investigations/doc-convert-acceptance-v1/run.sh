#!/usr/bin/env bash
# ADR 0020 v1 acceptance run through convert-cli. Prints each case's exit
# code, stderr and the first lines of stdout.
set -u
BIN="$HOME/.cache/linchpin-apps/target/debug/convert-cli"
M="$HOME/.cache/linchpin-apps/ocr-models/monkt-ppocr-en"
OCR=(--ocr --det "$M/ch_PP-OCRv3_det.onnx" --rec "$M/en_PP-OCRv5_mobile_rec.onnx" --dict "$M/en_PP-OCRv5_dict.txt")
cd "${FIXTURES:?set FIXTURES to the prepared fixture directory}"

run() {
  local name="$1"; shift
  echo "=== $name"
  echo "\$ convert-cli $*" | sed "s#$M#\$MODELS#g"
  "$BIN" "$@" >out.stdout 2>out.stderr
  echo "exit=$?"
  echo "--- stderr"; cat out.stderr
  echo "--- stdout (first 14 lines)"; head -14 out.stdout
  echo
}

run "1 text pdf" text.pdf
run "3a scan pdf, ocr" "${OCR[@]}" out/scan.pdf
run "3a scan pdf, ocr, json" "${OCR[@]}" --json out/scan.pdf
run "3b scan pdf, no ocr" out/scan.pdf
run "3c scan pdf, --ocr, no models" --ocr out/scan.pdf
run "4a png, ocr" "${OCR[@]}" --json out/invoice.png
run "4b jpg, ocr" "${OCR[@]}" out/invoice.jpg
run "4c png, no ocr" out/invoice.png
run "5a blank scan, ocr" "${OCR[@]}" --json out/blank.pdf
run "5a2 blank page then scan, ocr" "${OCR[@]}" --json out/blank-plus-scan.pdf
run "5b mixed pdf, ocr" "${OCR[@]}" --json out/mixed.pdf
run "5c tiled pdf, ocr" "${OCR[@]}" out/tiled.pdf
run "6 docx" doc.docx
run "7 oversize docx" oversize.docx
run "8a truncated pdf" out/truncated.pdf
run "8b truncated docx" out/truncated.docx
run "8c empty pdf" empty.pdf
