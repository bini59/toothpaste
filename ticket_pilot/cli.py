"""tp: toothpaste (치약) CLI. tp = ToothPaste."""
from __future__ import annotations

import argparse
import sys
from collections.abc import Sequence

from . import cli_config, cli_eval, cli_gardener, cli_jobs, cli_ops, cli_pipeline, notion_write, ticket_write
from .cli_common import not_docker

_not_docker = not_docker

__all__ = ["_not_docker", "main"]


def main(argv: Sequence[str] | None = None) -> None:
    argv = sys.argv[1:] if argv is None else argv
    parser = ticket_write.CreateParser if argv and argv[0] in ("ticket", "milestone") else argparse.ArgumentParser  # pyright: ignore[reportUnknownMemberType, reportUnknownVariableType]
    ap = parser(prog="tp", description="toothpaste (치약), tp = ToothPaste. 사용법: tp guide [주제]")
    sp = ap.add_subparsers(dest="cmd", required=True)
    cli_config.register(sp)
    notion_write.register(sp)  # pyright: ignore[reportUnknownMemberType]
    ticket_write.register(sp)  # pyright: ignore[reportUnknownMemberType]
    cli_pipeline.register(sp)
    cli_ops.register(sp, ap)
    cli_gardener.register(sp)
    cli_eval.register(sp)
    cli_jobs.register(sp)

    a = ap.parse_args(argv)
    a.fn(a)  # pyright: ignore[reportUnknownMemberType]


if __name__ == "__main__":
    main()
