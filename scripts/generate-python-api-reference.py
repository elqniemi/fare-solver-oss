#!/usr/bin/env python3
"""Generate the public Python API reference from the normative type stub."""

from __future__ import annotations

import argparse
import ast
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
STUB = ROOT / "bindings/python/fare_solver/__init__.pyi"
OUTPUT = ROOT / "docs/PYTHON-REFERENCE.md"


def annotation(value: ast.expr | None) -> str:
    return "None" if value is None else ast.unparse(value)


def signature(node: ast.FunctionDef | ast.AsyncFunctionDef) -> str:
    prefix = "async def" if isinstance(node, ast.AsyncFunctionDef) else "def"
    return f"{prefix} {node.name}({ast.unparse(node.args)}) -> {annotation(node.returns)}"


def public(name: str) -> bool:
    return not name.startswith("_") or name == "__init__"


def render() -> str:
    module = ast.parse(STUB.read_text(encoding="utf-8"), filename=str(STUB))
    lines = [
        "# Python API reference",
        "",
        "This reference is generated from the packaged `fare_solver` type stub. The normative",
        "behavior and error semantics are defined in [PYTHON-API.md](PYTHON-API.md).",
        "",
    ]
    for node in module.body:
        if isinstance(node, ast.ClassDef) and public(node.name):
            bases = ", ".join(ast.unparse(base) for base in node.bases)
            declaration = f"class {node.name}" + (f"({bases})" if bases else "")
            lines.extend((f"## `{node.name}`", "", f"```python\n{declaration}\n```", ""))
            for member in node.body:
                if isinstance(member, (ast.FunctionDef, ast.AsyncFunctionDef)) and public(
                    member.name
                ):
                    decorators = {ast.unparse(value) for value in member.decorator_list}
                    kind = "property" if "property" in decorators else "method"
                    if "classmethod" in decorators:
                        kind = "class method"
                    lines.extend(
                        (
                            f"### `{node.name}.{member.name}`",
                            "",
                            f"{kind.capitalize()}.",
                            "",
                            f"```python\n{signature(member)}\n```",
                            "",
                        )
                    )
                elif isinstance(member, ast.AnnAssign) and isinstance(member.target, ast.Name):
                    lines.extend(
                        (
                            f"### `{node.name}.{member.target.id}`",
                            "",
                            f"```python\n{member.target.id}: {annotation(member.annotation)}\n```",
                            "",
                        )
                    )
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and public(node.name):
            lines.extend(
                (
                    f"## `{node.name}`",
                    "",
                    f"```python\n{signature(node)}\n```",
                    "",
                )
            )
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and public(
            node.target.id
        ):
            lines.extend(
                (
                    f"## `{node.target.id}`",
                    "",
                    f"```python\n{node.target.id}: {annotation(node.annotation)}\n```",
                    "",
                )
            )
    return "\n".join(lines).rstrip() + "\n"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="fail if the reference is stale")
    arguments = parser.parse_args()
    generated = render()
    if arguments.check:
        if not OUTPUT.is_file() or OUTPUT.read_text(encoding="utf-8") != generated:
            raise SystemExit("docs/PYTHON-REFERENCE.md is stale; regenerate it")
        print("Python API reference is current")
        return 0
    OUTPUT.write_text(generated, encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
