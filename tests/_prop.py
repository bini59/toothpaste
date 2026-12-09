"""Deterministic stdlib property-based testing and golden fixture helpers (TOOTHPASTE-307)."""
from __future__ import annotations

import difflib
import functools
import hashlib
import json
import os
import random
import unittest
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Generic, TypeVar

T = TypeVar("T")


class AssumeReject(Exception):
    """Raised internally by assume(False) to skip an uninformative generated sample."""


def assume(cond: bool) -> None:
    if not cond:
        raise AssumeReject()


@dataclass(frozen=True)
class Strategy(Generic[T]):
    draw_fn: Callable[[random.Random], T]
    shrink_fn: Callable[[T], Iterable[T]] | None = None

    def draw(self, rng: random.Random) -> T:
        return self.draw_fn(rng)

    def shrink(self, value: T) -> Iterable[T]:
        if self.shrink_fn is None:
            return ()
        return self.shrink_fn(value)

    def map(self, fn: Callable[[T], Any]) -> Strategy[Any]:
        return Strategy(lambda rng: fn(self.draw(rng)), None)

    def filter(self, pred: Callable[[T], bool], *, max_tries: int = 50) -> Strategy[T]:
        def _draw(rng: random.Random) -> T:
            for _ in range(max_tries):
                cand = self.draw(rng)
                if pred(cand):
                    return cand
            raise AssumeReject()

        def _shrink(value: T) -> Iterable[T]:
            for cand in self.shrink(value):
                if pred(cand):
                    yield cand

        return Strategy(_draw, _shrink)


def just(value: T) -> Strategy[T]:
    return Strategy(lambda _rng: value, None)


def booleans() -> Strategy[bool]:
    return Strategy(
        lambda rng: bool(rng.getrandbits(1)),
        lambda v: (False,) if v else (),
    )


def integers(lo: int, hi: int) -> Strategy[int]:
    if lo > hi:
        raise ValueError(f"integers({lo}, {hi}): lo > hi")

    def _draw(rng: random.Random) -> int:
        # Bias slightly toward boundaries (lo, lo+1, 0, hi-1, hi).
        pick = rng.random()
        if pick < 0.08:
            return lo
        if pick < 0.16:
            return hi
        if pick < 0.22 and lo <= 0 <= hi:
            return 0
        return rng.randint(lo, hi)

    def _shrink(v: int) -> Iterable[int]:
        target = 0 if lo <= 0 <= hi else lo
        if v == target:
            return ()
        out: list[int] = [target]
        step = (v - target) // 2
        while abs(step) > 0:
            cand = target + step
            if lo <= cand <= hi and cand != v and cand not in out:
                out.append(cand)
            if abs(step) == 1:
                break
            step //= 2
        if v > target and lo <= v - 1 <= hi and (v - 1) not in out:
            out.append(v - 1)
        elif v < target and lo <= v + 1 <= hi and (v + 1) not in out:
            out.append(v + 1)
        return out

    return Strategy(_draw, _shrink)


def sampled_from(items: Sequence[T]) -> Strategy[T]:
    seq = tuple(items)
    if not seq:
        raise ValueError("sampled_from() requires a non-empty sequence")

    def _shrink(v: T) -> Iterable[T]:
        try:
            idx = seq.index(v)
        except ValueError:
            return ()
        return seq[:idx]

    return Strategy(lambda rng: seq[rng.randrange(len(seq))], _shrink)


def lists(
    elem: Strategy[T],
    *,
    min_size: int = 0,
    max_size: int = 8,
    unique: bool = False,
) -> Strategy[list[T]]:
    def _draw(rng: random.Random) -> list[T]:
        n = rng.randint(min_size, max_size)
        out: list[T] = []
        attempts = 0
        while len(out) < n and attempts < n * 10 + 10:
            attempts += 1
            item = elem.draw(rng)
            if unique and item in out:
                continue
            out.append(item)
        if len(out) < min_size:
            raise AssumeReject()
        return out

    def _shrink(val: list[T]) -> Iterable[list[T]]:
        if len(val) > min_size:
            yield val[:min_size]
            for i in range(len(val)):
                cand = val[:i] + val[i + 1 :]
                if len(cand) >= min_size:
                    yield cand
        for i, item in enumerate(val):
            for shrunk_item in elem.shrink(item):
                cand = val[:i] + [shrunk_item] + val[i + 1 :]
                if unique and len({repr(x) for x in cand}) != len(cand):
                    continue
                yield cand

    return Strategy(_draw, _shrink)


def text(
    alphabet: str = "abcdefghijklmnopqrstuvwxyz0123456789_-",
    *,
    min_size: int = 0,
    max_size: int = 12,
) -> Strategy[str]:
    def _draw(rng: random.Random) -> str:
        n = rng.randint(min_size, max_size)
        return "".join(rng.choice(alphabet) for _ in range(n))

    def _shrink(val: str) -> Iterable[str]:
        if len(val) > min_size:
            yield val[:min_size]
            yield val[:-1]

    return Strategy(_draw, _shrink)


def one_of(*strategies: Strategy[Any]) -> Strategy[Any]:
    if not strategies:
        raise ValueError("one_of() requires at least one strategy")

    def _draw(rng: random.Random) -> Any:
        return rng.choice(strategies).draw(rng)

    def _shrink(val: Any) -> Iterable[Any]:
        for strat in strategies:
            try:
                yield from strat.shrink(val)
            except Exception:  # noqa: BLE001
                continue

    return Strategy(_draw, _shrink)


def fixed_dicts(mapping: Mapping[str, Strategy[Any]]) -> Strategy[dict[str, Any]]:
    items = tuple(mapping.items())

    def _draw(rng: random.Random) -> dict[str, Any]:
        return {k: strat.draw(rng) for k, strat in items}

    def _shrink(val: dict[str, Any]) -> Iterable[dict[str, Any]]:
        for k, strat in items:
            if k in val:
                for shrunk in strat.shrink(val[k]):
                    yield {**val, k: shrunk}

    return Strategy(_draw, _shrink)


class _Drawer:
    def __init__(self, rng: random.Random) -> None:
        self._rng = rng

    def __call__(self, strat: Strategy[T]) -> T:
        return strat.draw(self._rng)


def composite(fn: Callable[[Callable[[Strategy[Any]], Any]], T]) -> Strategy[T]:
    def _draw(rng: random.Random) -> T:
        return fn(_Drawer(rng))

    return Strategy(_draw, None)


def _default_seed(qualname: str) -> int:
    raw = os.environ.get("TP_PROP_SEED")
    if raw:
        return int(raw)
    digest = hashlib.sha256(qualname.encode("utf-8")).digest()
    return int.from_bytes(digest[:8], "big")


def _shrink_tuple(
    strategies: tuple[Strategy[Any], ...],
    args: tuple[Any, ...],
    fails: Callable[[tuple[Any, ...]], BaseException | None],
    *,
    max_steps: int = 120,
) -> tuple[tuple[Any, ...], BaseException]:
    best = args
    best_exc = fails(best)
    assert best_exc is not None
    steps = 0
    improved = True
    while improved and steps < max_steps:
        improved = False
        for i, strat in enumerate(strategies):
            for cand_i in strat.shrink(best[i]):
                if steps >= max_steps:
                    break
                steps += 1
                cand = (*best[:i], cand_i, *best[i + 1 :])
                exc = fails(cand)
                if exc is not None:
                    best = cand
                    best_exc = exc
                    improved = True
                    break
            if improved:
                break
    return best, best_exc


def forall(
    *strategies: Strategy[Any],
    examples: int = 120,
    seed: int | None = None,
) -> Callable[[Callable[..., Any]], Callable[..., None]]:
    """Run a deterministic property test across generated inputs with automatic shrinking."""

    def decorator(fn: Callable[..., Any]) -> Callable[..., None]:
        @functools.wraps(fn)
        def wrapper(self: Any, *extra_args: Any, **extra_kwargs: Any) -> None:
            n_examples = int(os.environ.get("TP_PROP_EXAMPLES", str(examples)))
            use_seed = _default_seed(fn.__qualname__) if seed is None else seed
            rng = random.Random(use_seed)

            def try_case(drawn: tuple[Any, ...]) -> BaseException | None:
                try:
                    fn(self, *extra_args, *drawn, **extra_kwargs)
                except AssumeReject:
                    return None
                except Exception as exc:  # noqa: BLE001
                    return exc
                return None

            accepted = 0
            attempts = 0
            max_attempts = max(n_examples * 10, 50)
            while accepted < n_examples and attempts < max_attempts:
                attempts += 1
                try:
                    drawn = tuple(strat.draw(rng) for strat in strategies)
                except AssumeReject:
                    continue
                accepted += 1
                exc = try_case(drawn)
                if exc is not None:
                    min_drawn, min_exc = _shrink_tuple(strategies, drawn, try_case)
                    raise AssertionError(
                        f"Property {fn.__name__} failed on example {accepted}/{n_examples} "
                        f"(seed={use_seed})\n"
                        f"Minimal counterexample: {min_drawn!r}\n"
                        f"Original error ({type(min_exc).__name__}): {min_exc}"
                    ) from min_exc

            if accepted == 0:
                raise AssertionError(f"Property {fn.__name__} rejected all {attempts} generated inputs")

        return wrapper

    return decorator


def assert_golden_json(test_case: unittest.TestCase, path: Path, actual: Any) -> None:
    """Compare `actual` against a committed golden JSON file (or update when TP_UPDATE_GOLDEN=1)."""
    rendered = json.dumps(actual, indent=2, ensure_ascii=False, sort_keys=True) + "\n"
    if os.environ.get("TP_UPDATE_GOLDEN") == "1":
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(rendered, encoding="utf-8")
        return
    if not path.is_file():
        test_case.fail(f"Golden fixture missing: {path} (run with TP_UPDATE_GOLDEN=1 to generate)")
    expected_text = path.read_text(encoding="utf-8")
    expected_obj = json.loads(expected_text)
    actual_obj = json.loads(rendered)
    if actual_obj != expected_obj:
        diff = "".join(
            difflib.unified_diff(
                expected_text.splitlines(keepends=True),
                rendered.splitlines(keepends=True),
                fromfile=f"{path.name} (expected)",
                tofile=f"{path.name} (actual)",
            )
        )
        test_case.fail(f"Golden mismatch for {path.name}:\n{diff}")
