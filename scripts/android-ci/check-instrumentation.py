#!/usr/bin/env python3
"""Require at least one non-skipped test and reject reported failures."""
import pathlib
import sys
import xml.etree.ElementTree as ET

if len(sys.argv) != 2:
    sys.exit("Usage: check-instrumentation.py RESULTS_DIRECTORY")
files = list(pathlib.Path(sys.argv[1]).rglob("TEST-*.xml"))
if not files:
    sys.exit("No test result XML files found")
executed = 0
for path in files:
    root = ET.parse(path).getroot()
    cases = list(root.iter("testcase"))
    executed += sum(1 for case in cases if case.find("skipped") is None)
    if any(case.find("failure") is not None or case.find("error") is not None for case in cases):
        sys.exit(f"Test failures in {path}")
if not executed:
    sys.exit("No tests executed (all skipped or empty)")
print(f"Tests executed: {executed}")
