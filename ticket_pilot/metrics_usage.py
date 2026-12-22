"""Collect numeric metrics from completed ticket and review executions, once per runner log."""
from __future__ import annotations

import bisect
import json
import os
import re
import time
from collections import defaultdict
from pathlib import Path

from . import chat_usage, runner
from .agents import SHELL_TOOLS, codex, reader, timestamp  # noqa: F401 (timestamp is imported from here)
from .domain import slug
from .effects import active_effects
from .storage.records import meta_get, meta_set


def _now_time() -> float:
    eff = active_effects()
    return eff.clock.time() if eff is not None else time.time()


def _now_monotonic() -> float:
    eff = active_effects()
    return eff.clock.monotonic() if eff is not None else time.monotonic()

LOG_NAME = re.compile(r"(.+)-\d{8}-\d{6}-\d{6}\.log\.json$")
HELP = re.compile(r"\btp\s+(?:guide\b|screenshot\s+(?:[^\n;&|]*?\s+)?--help\b)")
SHELL_START = r"(?:^|[;&|\n]|\bdo\s+)\s*(?:(?:\w+=\S+|exec|nohup|npx)\s+)*"
DEV = re.compile(SHELL_START + r"(?:(?:npm|pnpm|yarn|bun)\s+(?:run\s+)?(?:dev|start)\b|"
                 r"(?:\S*/)?vite\b(?!\s+(?:build|preview|optimize)\b)"
                 r"(?=\s|$|[;&|])|"
                 r"(?:next|nuxt|astro)\s+dev\b|python(?:3)?\s+(?:-m\s+http\.server|manage\.py\s+runserver)\b|"
                 r"(?:uvicorn|gunicorn)\s+\w|flask\s+run\b|docker\s+compose\s+(?:up|restart)\b)")
WAIT = re.compile(SHELL_START + r"(?:sleep\s+(?:\d|\$)|for\s+\w+\s+in\s+\$\(\s*seq\b|until\s+)")
SCRIPT_CMD = re.compile(r"""["']?cmd["']?\s*:\s*(?:String\.raw\s*)?(?P<q>["'`])(?P<body>(?:\\.|(?!(?P=q))[\s\S])*)(?P=q)""")
SUBAGENT_TOOLS = {"agent", "task", "spawn_agent", "invoke_subagent"}


def _meta(log: Path) -> dict:
    try:
        return chat_usage._object(json.loads(Path(f"{log}.json").read_text()))
    except (OSError, ValueError):
        return {}


def _start(meta):
    start = meta.get("started")
    return start if type(start) in (float, int) and 0 < start <= _now_time() else None


def _model_meta(meta: dict) -> tuple[str | None, str | None, int | None]:
    """Extract (model, effort, ultracode) from runner .log.json metadata."""
    model = meta.get("model")
    effort = meta.get("effort")
    ultracode = meta.get("ultracode")
    model_val = model if isinstance(model, str) and model else None
    effort_val = effort if isinstance(effort, str) and effort else None
    if isinstance(ultracode, bool):
        ultra_val: int | None = int(ultracode)
    elif type(ultracode) is int and ultracode in (0, 1):
        ultra_val = ultracode
    else:
        ultra_val = None
    return model_val, effort_val, ultra_val


def register(con, handle, kind, ticket_gid=None, *, track_ws_set=False):
    if log := runner.log_path(handle):
        meta = _meta(log)
        model, effort, ultracode = _model_meta(meta)
        con.execute("""INSERT OR IGNORE INTO metric_agent_runs(
                         log,handle,kind,ticket_gid,started_at,has_ws_set,model,effort,ultracode)
                       VALUES(?,?,?,?,?,?,?,?,?)""",
                    (str(log), handle, kind, ticket_gid, _start(meta), 0 if track_ws_set else None,
                     model, effort, ultracode))


def workspace_signal(con, handle, *, exit_event=False):
    if log := runner.log_path(handle):
        sql = "exit_event=last_insert_rowid()" if exit_event else "has_ws_set=1"
        con.execute(f"UPDATE metric_agent_runs SET {sql} WHERE log=? AND has_ws_set IS NOT NULL", (str(log),))


def start_review(con, pr_url: str):
    """The review automation can cover several tickets in one process."""
    log = os.environ.get("TP_REVIEW_LOG")
    if os.environ.get("TP_AGENT") != "auto-review" or not log:
        return
    row = con.execute("SELECT ticket_gid FROM prs WHERE url=?", (pr_url,)).fetchone()
    if row and row["ticket_gid"]:
        con.execute("INSERT INTO metric_review_starts(log,at,ticket_gid) VALUES(?,?,?)",
                    (log, _now_time(), row["ticket_gid"]))
        con.commit()


def _discover_history(con):
    """Import retained runner logs, including relaunches whose handles were overwritten in runs."""
    if meta_get(con, "metrics_history_discovered"):
        return

    worktrees = defaultdict(set)
    handles = []
    for row in con.execute("""SELECT r.*, t.key FROM runs r LEFT JOIN tickets t ON t.gid=r.ticket_gid"""):
        if runner.is_handle(row["terminal"]):
            handles.append((row["terminal"], "work", row["ticket_gid"]))
        if row["worktree_path"] and row["ticket_gid"]:
            tag = slug(row["key"] or "")
            for name in (row["worktree_name"], tag, *(f"{tag}-{kind}" for kind in ("rework", "conflict", "unblock"))):
                if name:
                    worktrees[os.path.realpath(row["worktree_path"]), name].add(row["ticket_gid"])
    for item in (meta_get(con, "automations") or {}).get("items", []):
        if item.get("automationId") == "review":
            us = item.get("usageSummary") or {}
            handles.append((us.get("handle"), "review", None))
            for entry in us.get("handles") or ():
                if isinstance(entry, dict):
                    handles.append((entry.get("handle"), "review", None))
    for item in meta_get(con, "automation_runs", []):
        if item.get("automationId") == "review":
            handles.append((item.get("handle"), "review", None))

    entries = []
    for path in runner.LOGS.glob("*.log.json"):
        match = LOG_NAME.fullmatch(path.name)
        if not match:
            continue
        log = path.with_suffix("")
        tag = match[1]
        meta = _meta(log)
        if tag == "auto-review":
            entries.append((str(log), "review", None, _start(meta), *_model_meta(meta)))
        elif worktrees:
            cwd = meta.get("cwd")
            gids = worktrees.get((os.path.realpath(cwd), tag)) if isinstance(cwd, str) and "\0" not in cwd else None
            if gids and len(gids) == 1:
                entries.append((str(log), "work", next(iter(gids)), _start(meta), *_model_meta(meta)))
    with con:
        for handle, kind, gid in handles:
            register(con, handle, kind, gid)
        con.executemany(
            """INSERT OR IGNORE INTO metric_agent_runs(log,kind,ticket_gid,started_at,model,effort,ultracode)
               VALUES(?,?,?,?,?,?,?)""",
            entries,
        )
        meta_set(con, "metrics_history_discovered", True)


LEGACY_SAVES = """SELECT created_at,ticket_gid,CAST(strftime('%s',created_at) AS INTEGER) AS second FROM reviews
                  WHERE agent_log IS NULL AND source IS NULL AND NOT COALESCE(manual,0) AND ticket_gid IS NOT NULL"""


def review_saves(con):
    """All saved reviews at once, for callers that compute many windows:
    ({agent_log: rows}, legacy rows ordered by second, their seconds)."""
    by_log = defaultdict(list)
    for row in con.execute("SELECT agent_log,created_at,ticket_gid FROM reviews WHERE agent_log IS NOT NULL ORDER BY id"):
        by_log[row["agent_log"]].append(row)
    legacy = con.execute(f"{LEGACY_SAVES} AND second IS NOT NULL ORDER BY second,id").fetchall()
    return by_log, legacy, [row["second"] for row in legacy]


def _review_windows(con, log, start, end, saved=None, charge_setup=True, ticket_gid=None):
    """Return boundaries and owners. Charge shared setup/teardown to the first/last review.

    With charge_setup=False (review time), a recorded first review start is kept, so the setup before it belongs
    to no PR; a start inferred from saved reviews has no better bound than the run start either way."""
    starts = [tuple(r) for r in con.execute("""SELECT at,ticket_gid FROM metric_review_starts
                                               WHERE log=? AND at BETWEEN ? AND ? ORDER BY at""", (str(log), start, end))]
    if saved is None:
        saves = con.execute("SELECT created_at,ticket_gid FROM reviews WHERE agent_log=? ORDER BY id", (str(log),)).fetchall()
    else:
        saves = saved[0].get(str(log), [])
    if not (starts or saves):
        if ticket_gid:
            return (start,), (ticket_gid,)
        # Older automations saved reviews in order. The saved second (inclusive) ends that PR's share.
        if saved is None:
            saves = con.execute(f"{LEGACY_SAVES} AND second BETWEEN ? AND ? ORDER BY second,id",
                                (int(start), int(end))).fetchall()
        else:
            _, legacy, seconds = saved
            saves = legacy[bisect.bisect_left(seconds, int(start)):bisect.bisect_right(seconds, int(end))]
    previous_save = start
    for save in saves:
        at = timestamp(save["created_at"])
        gid = save["ticket_gid"]
        if at is None or not gid:
            continue
        end_of_review = min(at + 1, end)
        if not any(previous_save <= boundary < end_of_review and owner == gid for boundary, owner in starts):
            starts.append((min(previous_save, end_of_review), gid))
        previous_save = end_of_review
    if not starts:
        return [], []
    starts.sort(key=lambda row: row[0])
    if charge_setup:
        starts[0] = (start, starts[0][1])
    boundaries, owners = zip(*starts)
    return boundaries, owners


def _add(total, counts):
    return tuple(a + b for a, b in zip(total or (0, 0, 0, 0), counts))


def measure(log: Path, meta: dict, start: float, end: float, boundaries=(), owners=(), decode_zst=True):
    """Read the session's transcripts. Return token counts (input, cache read, cache write, output), numeric tool
    counts, review token shares (the same 4-tuples), and subagent call/token totals. decode_zst=False: the caller
    already found the decoder down, so a compressed rollout raises DecoderUnavailable without another attempt (a plain
    one is still read)."""
    seen = set()
    patterns = [0, 0, 0]
    tokens = None
    shares = dict.fromkeys(owners)
    subagent_calls = 0
    subagent_tokens = 0

    def on_call(at, counts):
        nonlocal tokens
        tokens = _add(tokens, counts)
        if owners:
            owner = owners[max(0, bisect.bisect_right(boundaries, at) - 1)]
            shares[owner] = _add(shares[owner], counts)

    def on_subagent_call(at, counts):
        nonlocal subagent_tokens
        subagent_tokens += sum(counts)

    def on_tool(ident, name, args):
        nonlocal subagent_calls
        if isinstance(ident, str):
            if ident in seen:
                return
            seen.add(ident)
        else:
            return
        name = name.lower().rsplit(".", 1)[-1].rsplit(":", 1)[-1] if isinstance(name, str) else ""
        if name in SUBAGENT_TOOLS:
            subagent_calls += 1
        if name == "exec" and isinstance(args, str):  # Codex's script tool can invoke several shell calls
            commands = [m["body"].replace(r"\n", "\n") for m in SCRIPT_CMD.finditer(args)]
        elif name in SHELL_TOOLS and isinstance(args, dict):
            command = next((v for k in ("command", "cmd", "CommandLine") if (v := args.get(k)) is not None), None)
            if isinstance(command, list):
                command = " ".join(x for x in command if isinstance(x, str))
            elif isinstance(command, str) and command.startswith('"'):
                try:
                    unwrapped = json.loads(command)
                except ValueError:
                    pass
                else:
                    if isinstance(unwrapped, str):
                        command = unwrapped
            commands = [command] if isinstance(command, str) else []
        else:
            commands = []
        for i, pattern in enumerate((HELP, DEV, WAIT)):
            patterns[i] += any(pattern.search(command) for command in commands)

    tool, session = runner.log_session(log, meta)
    tool = tool if isinstance(tool, str) else None
    readable = False
    if (adapter := reader(tool)) and (path := adapter.locate(meta, session, subagents=True)):
        if path.suffix == ".zst" and not decode_zst:
            raise codex.DecoderUnavailable(f"cannot decode {path}")
        usage = adapter.read(path, start, end, on_call=on_call, on_tool=on_tool,
                             on_subagent_call=on_subagent_call, subagents=True)
        readable = usage is not None
    return (tool, tokens, len(seen) if readable else None, patterns, shares,
            subagent_calls if readable else None, subagent_tokens if readable else None)


def _total(counts):
    return None if counts is None else sum(counts)


def live_usage(handle: str | None, *, start: float | None = None, end: float | None = None) -> tuple[int | None, int | None]:
    """Read cumulative (tool_calls, total_tokens) for an active runner handle.
    Returns (None, None) when metadata or transcript is missing/unreadable so callers can safely ignore it."""
    log = runner.log_path(handle)
    if log is None:
        return None, None
    meta = _meta(log)
    if not meta:
        return None, None
    started = start if start is not None else _start(meta)
    if started is None:
        return None, None
    until = end if end is not None else _now_time()
    try:
        _, tokens, calls, *_ = measure(log, meta, started, until)
    except (OSError, ValueError, TypeError, OverflowError):
        return None, None
    return calls, _total(tokens)


def _split(counts):
    return (None,) * 4 if counts is None else counts


SPLIT = "input_tokens,cache_read_tokens,cache_write_tokens,output_tokens"


def _save_split(con, log, gid, used):
    """The review share's split lives in its own table: metric_review_tokens keeps its four columns, so the code
    from before TOOTHPASTE-123 (INSERT ... VALUES(?,?,?,?)) still writes it after a rollback."""
    if used is None:
        con.execute("DELETE FROM metric_review_token_split WHERE log=? AND ticket_gid=?", (str(log), gid))
    else:
        con.execute(f"INSERT OR REPLACE INTO metric_review_token_split(log,ticket_gid,{SPLIT}) VALUES(?,?,?,?,?,?)",
                    (str(log), gid, *used))


def _save_shares(con, log, boundaries, owners, shares):
    for gid, used in shares.items():
        con.execute("INSERT OR REPLACE INTO metric_review_tokens(log,ticket_gid,started_at,tokens) VALUES(?,?,?,?)",
                    (str(log), gid, boundaries[owners.index(gid)], _total(used)))
        _save_split(con, log, gid, used)


def _backfill_split(con, row, tokens, shares):
    """Fill the split of a run measured before it, only where the re-read adds up to the earlier total. A re-read that
    finds part of the transcripts (the parent file gone, a subagent file left) or a different review window must not
    replace what was measured with less: the earlier totals are never changed here, and a run or review share whose
    re-read total differs keeps its total without a split (split_unreadable = 1 on the run)."""
    log = row["log"]
    if tokens is None or sum(tokens) != row["tokens"]:
        con.execute("UPDATE metric_agent_runs SET split_unreadable=1 WHERE log=?", (log,))
        return
    con.execute(f"UPDATE metric_agent_runs SET ({SPLIT})=(?,?,?,?) WHERE log=?", (*tokens, log))
    earlier = dict(con.execute("SELECT ticket_gid,tokens FROM metric_review_tokens WHERE log=?", (log,)).fetchall())
    for gid, used in shares.items():
        if used is not None and gid in earlier and earlier[gid] == sum(used):
            _save_split(con, log, gid, used)


def _end(row, log, start):
    handle = row["handle"]
    if handle and runner.running(handle):
        return None
    try:
        return max(start, Path(f"{log}.exit").stat().st_mtime)
    except OSError:
        # Killed or historical overwritten handles may lack an exit file.
        try:
            return max(start, log.stat().st_mtime)
        except OSError:
            return start


def _apply_subagent_backfill(con, row, tool, tokens, calls, patterns, boundaries, owners, shares,
                             sub_calls, sub_tokens):
    """Fill subagent_calls/subagent_tokens on a previously completed run. For Codex runs measured before child
    rollouts were included, update tokens, token split, tool counts, and review shares when child rollouts add
    tokens on top of the earlier parent total; otherwise keep earlier totals untouched."""
    if sub_calls is None:
        return
    log = row["log"]
    earlier = row["tokens"]
    total = _total(tokens)
    if (tool == "codex" and total is not None and sub_tokens
            and (earlier or 0) == total - sub_tokens):
        con.execute("""UPDATE metric_agent_runs SET tool=COALESCE(?,tool),tokens=?,tool_calls=?,
                       help_calls=?,dev_calls=?,wait_calls=?,input_tokens=?,cache_read_tokens=?,
                       cache_write_tokens=?,output_tokens=?,split_unreadable=NULL,
                       subagent_calls=?,subagent_tokens=? WHERE log=?""",
                    (tool, total, calls, *patterns, *_split(tokens), sub_calls, sub_tokens, log))
        if row["kind"] == "review":
            _save_shares(con, log, boundaries, owners, shares)
        return
    if earlier is not None and total != earlier:
        return
    con.execute("UPDATE metric_agent_runs SET subagent_calls=?,subagent_tokens=? WHERE log=?",
                (sub_calls, sub_tokens, log))


def collect(con, batch=40, budget=8):
    """Called under the tick lock. Commit one execution at a time without a DB lock during transcript I/O."""
    _discover_history(con)
    _backfill_codex(con)
    _backfill_agy(con)
    _backfill_subagents(con)
    _backfill_model_meta(con)
    deadline = _now_monotonic() + budget
    # Runs whose zstd decoder failed (unmeasured runs and split backfills alike) go last, the one tried longest ago
    # first. A decoder that keeps failing on one rollout, or a slow one that uses up the budget, must not keep readable
    # runs, or the other waiting runs, from their turn (TOOTHPASTE-117).
    waits = meta_get(con, DECODER_WAITS) or {}
    before = dict(waits)
    # TOOTHPASTE-123 backfill: executions measured before the token split (a total without input_tokens) are read
    # again over the same window, after the executions that were never measured.
    query = """SELECT * FROM metric_agent_runs WHERE finished_at IS NULL
                 OR (finished_at>0 AND started_at IS NOT NULL AND tokens IS NOT NULL
                     AND input_tokens IS NULL AND split_unreadable IS NULL)"""
    rows = con.execute(query).fetchall()
    seen_logs = {r["log"] for r in rows}
    # Finished runs whose tokens wait for a decoder keep their times (active time counts them) and are listed apart.
    if listed := set(meta_get(con, TOKEN_RETRY) or []):
        waiting = [r for r in con.execute(RETRY_QUERY) if r["log"] in listed]
        rows += [r for r in waiting if r["log"] not in seen_logs]
        seen_logs.update(r["log"] for r in waiting)
        if (retry := {r["log"] for r in waiting}) != listed:
            with con:
                _set_retry(con, retry)
    else:
        retry = set()
    if sub_listed := set(meta_get(con, SUBAGENT_RETRY) or []):
        sub_waiting = [r for r in con.execute(SUBAGENT_RETRY_QUERY) if r["log"] in sub_listed]
        rows += [r for r in sub_waiting if r["log"] not in seen_logs]
        seen_logs.update(r["log"] for r in sub_waiting)
        if (subagent_retry := {r["log"] for r in sub_waiting}) != sub_listed:
            with con:
                _set_subagent_retry(con, subagent_retry)
    else:
        subagent_retry = set()
    rows.sort(key=lambda r: (r["log"] in waits, waits.get(r["log"], 0), r["finished_at"] is not None,
                             -(r["started_at"] or 0)))
    try:
        done = _collect_rows(con, rows, waits, batch, deadline, retry, subagent_retry)
    finally:
        pending = ({r["log"] for r in con.execute(query)}
                   | set(meta_get(con, TOKEN_RETRY) or [])
                   | set(meta_get(con, SUBAGENT_RETRY) or []))
        if (waits := {log: at for log, at in waits.items() if log in pending}) != before:
            with con:
                meta_set(con, DECODER_WAITS, waits)
    return done


DECODER_WAITS = "codex_decoder_waits"
# Logs of finished runs whose session is still to be read for tokens (a compressed rollout without a working decoder,
# or a Codex run from before .jsonl.zst was read). Their started_at/finished_at stay as recorded.
TOKEN_RETRY = "codex_token_retry"
RETRY_QUERY = "SELECT * FROM metric_agent_runs WHERE finished_at>0 AND started_at IS NOT NULL AND tokens IS NULL"
SUBAGENT_RETRY = "subagent_metrics_retry"
SUBAGENT_RETRY_QUERY = "SELECT * FROM metric_agent_runs WHERE finished_at>0 AND started_at IS NOT NULL AND subagent_calls IS NULL"


def _set_retry(con, retry):
    meta_set(con, TOKEN_RETRY, sorted(retry))


def _set_subagent_retry(con, retry):
    meta_set(con, SUBAGENT_RETRY, sorted(retry))


def _collect_rows(con, rows, waits, batch, deadline, retry, subagent_retry):
    done = 0
    decoder_down = False
    for row in rows:
        log = Path(row["log"])
        meta = _meta(log)
        start = _start(meta)
        model, effort, ultracode = _model_meta(meta)
        if row["log"] in retry:
            start, end = row["started_at"], row["finished_at"]
            boundaries, owners = (
                _review_windows(con, log, start, end, ticket_gid=row["ticket_gid"])
                if row["kind"] == "review" else ((), ())
            )
            try:
                tool, tokens, calls, patterns, shares, sub_calls, sub_tokens = measure(
                    log, meta, start, end, boundaries, owners, not decoder_down)
            except codex.DecoderUnavailable as e:
                waits[row["log"]] = _now_time()
                decoder_down = decoder_down or not isinstance(e, codex.DecoderKilled)
                if _now_monotonic() >= deadline:
                    break
                continue
            except (OSError, ValueError, TypeError, OverflowError):
                tokens = calls = sub_calls = sub_tokens = None
            retry.discard(row["log"])
            in_subagent = row["log"] in subagent_retry
            if in_subagent:
                subagent_retry.discard(row["log"])
            with con:
                # A re-read that finds nothing keeps what was measured before; the times never change here.
                if tokens is not None or calls is not None:
                    con.execute("""UPDATE metric_agent_runs SET tool=COALESCE(?,tool),tokens=?,tool_calls=?,
                                   help_calls=?,dev_calls=?,wait_calls=?,input_tokens=?,cache_read_tokens=?,
                                   cache_write_tokens=?,output_tokens=?,subagent_calls=?,subagent_tokens=?,
                                   model=COALESCE(model,?),effort=COALESCE(effort,?),ultracode=COALESCE(ultracode,?)
                                   WHERE log=?""",
                                (tool, _total(tokens), calls, *patterns, *_split(tokens),
                                 sub_calls, sub_tokens, model, effort, ultracode, str(log)))
                    _save_shares(con, log, boundaries, owners, shares)
                elif model is not None or effort is not None or ultracode is not None:
                    con.execute("""UPDATE metric_agent_runs
                                   SET model=COALESCE(model,?),effort=COALESCE(effort,?),ultracode=COALESCE(ultracode,?)
                                   WHERE log=?""",
                                (model, effort, ultracode, str(log)))
                _set_retry(con, retry)
                if in_subagent:
                    _set_subagent_retry(con, subagent_retry)
        elif row["finished_at"] is not None:
            start, end = row["started_at"], row["finished_at"]
            boundaries, owners = (
                _review_windows(con, log, start, end, ticket_gid=row["ticket_gid"])
                if row["kind"] == "review" else ((), ())
            )
            try:
                tool, tokens, calls, patterns, shares, sub_calls, sub_tokens = measure(
                    log, meta, start, end, boundaries, owners, not decoder_down)
            except codex.DecoderUnavailable as e:
                # A compressed rollout that could not be decoded now: read it on a later tick, after the others.
                # Without a decoder, later compressed rollouts are skipped without another attempt (plain .jsonl ones
                # still fill); a decoder killed on this rollout leaves the others their try. A skipped one goes to the
                # back too: locating its rollout took time, and the plain ones behind it must get their turn on a
                # later tick even when that search uses up the budget.
                waits[row["log"]] = _now_time()
                decoder_down = decoder_down or not isinstance(e, codex.DecoderKilled)
                if _now_monotonic() >= deadline:
                    break
                continue
            except (OSError, ValueError, TypeError, OverflowError):
                tool, tokens, calls, patterns, shares, sub_calls, sub_tokens = None, None, None, (0, 0, 0), {}, None, None
            needs_split = (row["tokens"] is not None and row["input_tokens"] is None
                           and row["split_unreadable"] is None)
            in_subagent = row["log"] in subagent_retry
            if in_subagent:
                subagent_retry.discard(row["log"])
            with con:
                if needs_split:
                    _backfill_split(con, row, tokens, shares)
                if in_subagent:
                    _apply_subagent_backfill(con, row, tool, tokens, calls, patterns,
                                             boundaries, owners, shares, sub_calls, sub_tokens)
                    _set_subagent_retry(con, subagent_retry)
        elif start is None:
            if row["handle"] and runner.running(row["handle"]):
                continue
            # Retain a coverage entry for the missing execution. It has no usable weekly timestamp.
            con.execute("UPDATE metric_agent_runs SET finished_at=0 WHERE log=?", (str(log),))
            con.commit()
        elif (end := _end(row, log, start)) is not None:
            boundaries, owners = (
                _review_windows(con, log, start, end, ticket_gid=row["ticket_gid"])
                if row["kind"] == "review" else ((), ())
            )
            try:
                tool, tokens, calls, patterns, shares, sub_calls, sub_tokens = measure(
                    log, meta, start, end, boundaries, owners)
            except codex.DecoderUnavailable as e:
                # zstd is missing, cannot run or was killed: record the run's times now (active time needs no
                # session) and read its tokens on a later tick, after the others. It does not count toward the
                # batch (TOOTHPASTE-117).
                waits[row["log"]] = _now_time()
                retry.add(row["log"])
                tool = runner.log_session(log, meta)[0]
                with con:
                    con.execute("""UPDATE metric_agent_runs
                                   SET started_at=?,finished_at=?,tool=?,
                                       model=COALESCE(model,?),effort=COALESCE(effort,?),ultracode=COALESCE(ultracode,?)
                                   WHERE log=?""",
                                (start, end, tool if isinstance(tool, str) else None, model, effort, ultracode, str(log)))
                    _set_retry(con, retry)
                # Without a decoder the split backfill skips compressed rollouts this tick; a kill on this rollout does
                # not stop the others.
                decoder_down = decoder_down or not isinstance(e, codex.DecoderKilled)
                if _now_monotonic() >= deadline:
                    break
                continue
            except (OSError, ValueError, TypeError, OverflowError):
                # An unreadable retained log still counts toward coverage and must not hold up newer runs.
                tool, tokens, calls, patterns, shares, sub_calls, sub_tokens = (
                    None, None, None, (0, 0, 0), dict.fromkeys(owners), None, None)
            with con:
                con.execute("""UPDATE metric_agent_runs SET started_at=?,finished_at=?,tool=?,tokens=?,tool_calls=?,
                               help_calls=?,dev_calls=?,wait_calls=?,input_tokens=?,cache_read_tokens=?,
                               cache_write_tokens=?,output_tokens=?,subagent_calls=?,subagent_tokens=?,
                               model=COALESCE(model,?),effort=COALESCE(effort,?),ultracode=COALESCE(ultracode,?)
                               WHERE log=?""",
                            (start, end, tool, _total(tokens), calls, *patterns, *_split(tokens),
                             sub_calls, sub_tokens, model, effort, ultracode, str(log)))
                _save_shares(con, log, boundaries, owners, shares)
        else:
            continue
        done += 1
        if done >= batch or _now_monotonic() >= deadline:
            break
    return done


BACKFILL = "codex_zst_backfill"


def _backfill_codex(con):
    """TOOTHPASTE-117, once per DB: the reader used to miss Codex 0.171+ compressed rollouts (.jsonl.zst). List the
    finished Codex runs without tokens in TOKEN_RETRY so collect() reads their tokens again. Their times stay, so the
    active time already reported does not disappear while a run waits for a decoder. Runs whose metadata is gone are
    left alone: collect() could not find their session."""
    if meta_get(con, BACKFILL):
        return
    rows = con.execute(f"{RETRY_QUERY} AND tool='codex'")
    logs = {row["log"] for row in rows.fetchall() if _start(_meta(Path(row["log"]))) is not None}
    with con:
        _set_retry(con, logs | set(meta_get(con, TOKEN_RETRY) or []))
        meta_set(con, BACKFILL, _now_time())


AGY_BACKFILL = "agy_transcript_backfill"


def _backfill_agy(con):
    """TOOTHPASTE-154, once per DB: list finished agy runs without tokens in TOKEN_RETRY once an agy session reader is
    available, so collect() fills their tokens, tool calls, and review shares while keeping their recorded times. Runs
    whose metadata is gone are left alone: collect() could not find their session."""
    if meta_get(con, AGY_BACKFILL) or reader("agy") is None:
        return
    rows = con.execute(f"{RETRY_QUERY} AND tool='agy'")
    logs = {row["log"] for row in rows.fetchall() if _start(_meta(Path(row["log"]))) is not None}
    with con:
        _set_retry(con, logs | set(meta_get(con, TOKEN_RETRY) or []))
        meta_set(con, AGY_BACKFILL, _now_time())


SUBAGENT_BACKFILL = "subagent_metrics_backfill"


def _backfill_subagents(con):
    """TOOTHPASTE-162, once per DB: list finished runs without subagent_calls in SUBAGENT_RETRY so collect() fills
    their subagent_calls and subagent_tokens (and updates Codex tokens/split/tool counts when child rollouts add
    tokens). Runs already in TOKEN_RETRY or whose metadata is gone are left alone."""
    if meta_get(con, SUBAGENT_BACKFILL):
        return
    token_retry = set(meta_get(con, TOKEN_RETRY) or [])
    rows = con.execute(SUBAGENT_RETRY_QUERY)
    logs = {row["log"] for row in rows.fetchall()
            if row["log"] not in token_retry and _start(_meta(Path(row["log"]))) is not None}
    with con:
        _set_subagent_retry(con, logs | set(meta_get(con, SUBAGENT_RETRY) or []))
        meta_set(con, SUBAGENT_BACKFILL, _now_time())


MODEL_META_BACKFILL = "model_meta_backfill"


def _backfill_model_meta(con):
    """TOOTHPASTE-571, once per DB: backfill model, effort, and ultracode on completed metric_agent_runs
    rows where model IS NULL from their remaining .log.json files. Unreadable logs stay NULL."""
    if meta_get(con, MODEL_META_BACKFILL):
        return
    rows = con.execute(
        "SELECT log, model, effort, ultracode FROM metric_agent_runs WHERE finished_at > 0 AND model IS NULL"
    ).fetchall()
    updates = []
    for row in rows:
        meta = _meta(Path(row["log"]))
        if not meta:
            continue
        model, effort, ultracode = _model_meta(meta)
        if (
            model is not None
            or (row["effort"] is None and effort is not None)
            or (row["ultracode"] is None and ultracode is not None)
        ):
            updates.append((model, effort, ultracode, row["log"]))
    with con:
        if updates:
            con.executemany(
                """UPDATE metric_agent_runs
                   SET model=COALESCE(model,?), effort=COALESCE(effort,?), ultracode=COALESCE(ultracode,?)
                   WHERE log=?""",
                updates,
            )
        meta_set(con, MODEL_META_BACKFILL, _now_time())
