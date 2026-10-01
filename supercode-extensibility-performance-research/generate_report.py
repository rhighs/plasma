#!/usr/bin/env python3
"""Render the quick-research artifacts as a source-graded Markdown brief."""

import json
import re
from pathlib import Path

import yaml


ROOT = Path(__file__).resolve().parent
RESULTS = ROOT / "results"
FIELDS = ROOT / "fields.yaml"
REPORT = ROOT / "report.md"
INTERNAL = {"_contract", "_claims", "_critique", "uncertain", "_attempts"}


def normalize(value):
    return re.sub(r"[^a-z0-9]+", "_", str(value).lower()).strip("_")


def empty(value):
    return value is None or value == "" or (isinstance(value, str) and "[uncertain]" in value.lower())


def render(value):
    if isinstance(value, list):
        return "<br>".join(f"- {render(item)}" for item in value)
    if isinstance(value, dict):
        return "<br>".join(f"**{key}:** {render(item)}" for key, item in value.items())
    text = str(value).strip().replace("\n", "<br>")
    return re.sub(r"(?<=[.!?])\s+(?=[A-Z`\"“])", "<br><br>", text)


def value(data, group, name):
    return data.get(group, {}).get(name)


def claim(data, group, name):
    return data.get("_claims", {}).get(f"{normalize(group)}.{name}", {})


def evidence(data, group, name):
    item = claim(data, group, name)
    if not item:
        return ""
    tokens = []
    if item.get("confidence"):
        tokens.append(f"**[{item['confidence']}]**")
    if item.get("contested"):
        tokens.append("**[contested]**")
    if item.get("confidence") == "low":
        tokens.append(render(item.get("reason", "Partially supported")))
    tokens.extend(f"[source {index}]({url})" for index, url in enumerate(item.get("sources", []), 1))
    return " ".join(tokens)


def main():
    schema = yaml.safe_load(FIELDS.read_text(encoding="utf-8"))
    groups = schema["fields"]
    results = [(path, json.loads(path.read_text(encoding="utf-8"))) for path in sorted(RESULTS.glob("*.json"))]
    integrated = next((data for _, data in results if value(data, "Basic Information", "item_name") == "Integrated product direction"), None)
    lines = [
        "# Supercode: extensibility, interaction performance, and memory footprint",
        "",
        "> A five-item quick-research brief based on the inspected checkout and external platform documentation. It distinguishes existing implementation facts, code-read risks, recommendations, and measured baselines.",
        "> Confidence grades assess support for each claim—not whether a product direction is good. **High** is direct support; **medium** is qualified support; **low** is partial, broad, or recommendation-heavy synthesis.",
        "",
        "## Bottom line",
        "",
    ]
    if integrated:
        for name, heading in [
            ("recommended_direction", "Recommended product rule"),
            ("performance_and_memory_implications", "Why it protects speed and memory"),
            ("measurement_and_acceptance_signals", "What must be measured"),
        ]:
            item = value(integrated, "Strategic Assessment", name)
            if empty(item):
                continue
            lines.extend([f"### {heading}", "", f"{render(item)} {evidence(integrated, 'Strategic Assessment', name)}".rstrip(), ""])

    lines.extend(["## Evidence by item", ""])
    for _, data in results:
        title = value(data, "Basic Information", "item_name")
        lines.extend([f"### {title}", ""])
        for group, definitions in groups.items():
            present = [(field["name"], value(data, group, field["name"])) for field in definitions]
            present = [(name, item) for name, item in present if not empty(item)]
            if not present:
                continue
            lines.extend([f"#### {group}", ""])
            for name, item in present:
                lines.append(f"- **{name.replace('_', ' ').title()}:** {render(item)} {evidence(data, group, name)}".rstrip())
            lines.append("")
        if data.get("uncertain"):
            lines.extend(["#### Uncertain fields", "", *[f"- {item}" for item in data["uncertain"]], ""])

    lines.extend([
        "## Guardrails for interpreting this brief",
        "",
        "- Existing hooks, slots, tests, or queues are mechanisms, not proof of universal performance or safety.",
        "- Documented RSS is a workload/platform baseline, not a leak diagnosis.",
        "- Recommendations deliberately favor a host-owned public UI contract and explicit resource bounds over a broad raw in-process API.",
        "",
    ])
    REPORT.write_text("\n".join(lines), encoding="utf-8")
    print(f"Wrote {REPORT} from {len(results)} result(s)")


if __name__ == "__main__":
    main()
