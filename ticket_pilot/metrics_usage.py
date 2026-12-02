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
from .core import meta_get, meta_set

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


def _meta(log: Path) -> dict:
    try:
        return chat_usage._object(json.loads(Path(f"{log}.json").read_text()))
    except (OSError, ValueError):
        return {}


def _start(meta):
    start = meta.get("started")
    return start if type(start) in (float, int) and 0 < start <= time.time() else None


def register(con, handle, kind, ticket_gid=None, *, track_ws_set=False):
    if log := runner.log_path(handle):
        con.execute("""INSERT OR IGNORE INTO metric_agent_runs(log,handle,kind,ticket_gid,started_at,has_ws_set)
                       VALUES(?,?,?,?,?,?)""",
                    (str(log), handle, kind, ticket_gid, _start(_meta(log)), 0 if track_ws_set else None))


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
                    (log, time.time(), row["ticket_gid"]))
        con.commit()


def _discover_history(con):
    """Import retained runner logs, including relaunches whose handles were overwritten in runs."""
    if meta_get(con, "metrics_history_discovered"):
        return
    from .briefs import slug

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
            handles.append(((item.get("usageSummary") or {}).get("handle"), "review", None))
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
            entries.append((str(log), "review", None, _start(meta)))
        elif worktrees:
            cwd = meta.get("cwd")
            gids = worktrees.get((os.path.realpath(cwd), tag)) if isinstance(cwd, str) and "\0" not in cwd else None
            if gids and len(gids) == 1:
                entries.append((str(log), "work", next(iter(gids)), _start(meta)))
    with con:
        for handle, kind, gid in handles:
            register(con, handle, kind, gid)
        con.executemany("INSERT OR IGNORE INTO metric_agent_runs(log,kind,ticket_gid,started_at) VALUES(?,?,?,?)", entries)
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


def _review_windows(con, log, start, end, saved=None, charge_setup=True):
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
    counts and review token shares (the same 4-tuples). decode_zst=False: the caller already found the decoder down,
    so a compressed rollout raises DecoderUnavailable without another attempt (a plain one is still read)."""
    seen = set()
    patterns = [0, 0, 0]
    tokens = None
    shares = dict.fromkeys(owners)

    def on_call(at, counts):
        nonlocal tokens
        tokens = _add(tokens, counts)
        if owners:
            owner = owners[max(0, bisect.bisect_right(boundaries, at) - 1)]
            shares[owner] = _add(shares[owner], counts)

    def on_tool(ident, name, args):
        if isinstance(ident, str):
            if ident in seen:
                return
            seen.add(ident)
        else:
            return
        name = name.lower().rsplit(".", 1)[-1] if isinstance(name, str) else ""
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
        usage = adapter.read(path, start, end, on_call=on_call, on_tool=on_tool, subagents=True)
        readable = usage is not None
    return tool, tokens, len(seen) if readable else None, patterns, shares


def _total(counts):
    return None if counts is None else sum(counts)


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


def collect(con, batch=40, budget=8):
    """Called under the tick lock. Commit one execution at a time without a DB lock during transcript I/O."""
    _discover_history(con)
    _backfill_codex(con)
    _backfill_agy(con)
    deadline = time.monotonic() + budget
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
    # Finished runs whose tokens wait for a decoder keep their times (active time counts them) and are listed apart.
    if listed := set(meta_get(con, TOKEN_RETRY) or []):
        waiting = [r for r in con.execute(RETRY_QUERY) if r["log"] in listed]
        rows += waiting
        if (retry := {r["log"] for r in waiting}) != listed:
            with con:
                _set_retry(con, retry)
    else:
        retry = set()
    rows.sort(key=lambda r: (r["log"] in waits, waits.get(r["log"], 0), r["finished_at"] is not None,
                             -(r["started_at"] or 0)))
    try:
        done = _collect_rows(con, rows, waits, batch, deadline, retry)
    finally:
        pending = {r["log"] for r in con.execute(query)} | set(meta_get(con, TOKEN_RETRY) or [])
        if (waits := {log: at for log, at in waits.items() if log in pending}) != before:
            with con:
                meta_set(con, DECODER_WAITS, waits)
    return done


DECODER_WAITS = "codex_decoder_waits"
# Logs of finished runs whose session is still to be read for tokens (a compressed rollout without a working decoder,
# or a Codex run from before .jsonl.zst was read). Their started_at/finished_at stay as recorded.
TOKEN_RETRY = "codex_token_retry"
RETRY_QUERY = "SELECT * FROM metric_agent_runs WHERE finished_at>0 AND started_at IS NOT NULL AND tokens IS NULL"


def _set_retry(con, retry):
    meta_set(con, TOKEN_RETRY, sorted(retry))


def _collect_rows(con, rows, waits, batch, deadline, retry):
    done = 0
    decoder_down = False
    for row in rows:
        log = Path(row["log"])
        meta = _meta(log)
        start = _start(meta)
        if row["log"] in retry:
            start, end = row["started_at"], row["finished_at"]
            boundaries, owners = _review_windows(con, log, start, end) if row["kind"] == "review" else ((), ())
            try:
                tool, tokens, calls, patterns, shares = measure(log, meta, start, end, boundaries, owners,
                                                                not decoder_down)
            except codex.DecoderUnavailable as e:
                waits[row["log"]] = time.time()
                decoder_down = decoder_down or not isinstance(e, codex.DecoderKilled)
                if time.monotonic() >= deadline:
                    break
                continue
            except (OSError, ValueError, TypeError, OverflowError):
                tokens = calls = None
            retry.discard(row["log"])
            with con:
                # A re-read that finds nothing keeps what was measured before; the times never change here.
                if tokens is not None or calls is not None:
                    con.execute("""UPDATE metric_agent_runs SET tool=COALESCE(?,tool),tokens=?,tool_calls=?,
                                   help_calls=?,dev_calls=?,wait_calls=?,input_tokens=?,cache_read_tokens=?,
                                   cache_write_tokens=?,output_tokens=? WHERE log=?""",
                                (tool, _total(tokens), calls, *patterns, *_split(tokens), str(log)))
                    _save_shares(con, log, boundaries, owners, shares)
                _set_retry(con, retry)
        elif row["finished_at"] is not None:
            start, end = row["started_at"], row["finished_at"]
            boundaries, owners = _review_windows(con, log, start, end) if row["kind"] == "review" else ((), ())
            try:
                tokens, shares = measure(log, meta, start, end, boundaries, owners, not decoder_down)[1::3]
            except codex.DecoderUnavailable as e:
                # A compressed rollout that could not be decoded now: read it on a later tick, after the others.
                # Without a decoder, later compressed rollouts are skipped without another attempt (plain .jsonl ones
                # still fill); a decoder killed on this rollout leaves the others their try. A skipped one goes to the
                # back too: locating its rollout took time, and the plain ones behind it must get their turn on a
                # later tick even when that search uses up the budget.
                waits[row["log"]] = time.time()
                decoder_down = decoder_down or not isinstance(e, codex.DecoderKilled)
                if time.monotonic() >= deadline:
                    break
                continue
            except (OSError, ValueError, TypeError, OverflowError):
                tokens, shares = None, {}
            with con:
                _backfill_split(con, row, tokens, shares)
        elif start is None:
            if row["handle"] and runner.running(row["handle"]):
                continue
            # Retain a coverage entry for the missing execution. It has no usable weekly timestamp.
            con.execute("UPDATE metric_agent_runs SET finished_at=0 WHERE log=?", (str(log),))
            con.commit()
        elif (end := _end(row, log, start)) is not None:
            boundaries, owners = _review_windows(con, log, start, end) if row["kind"] == "review" else ((), ())
            try:
                tool, tokens, calls, patterns, shares = measure(log, meta, start, end, boundaries, owners)
            except codex.DecoderUnavailable as e:
                # zstd is missing, cannot run or was killed: record the run's times now (active time needs no
                # session) and read its tokens on a later tick, after the others. It does not count toward the
                # batch (TOOTHPASTE-117).
                waits[row["log"]] = time.time()
                retry.add(row["log"])
                tool = runner.log_session(log, meta)[0]
                with con:
                    con.execute("UPDATE metric_agent_runs SET started_at=?,finished_at=?,tool=? WHERE log=?",
                                (start, end, tool if isinstance(tool, str) else None, str(log)))
                    _set_retry(con, retry)
                # Without a decoder the split backfill skips compressed rollouts this tick; a kill on this rollout does
                # not stop the others.
                decoder_down = decoder_down or not isinstance(e, codex.DecoderKilled)
                if time.monotonic() >= deadline:
                    break
                continue
            except (OSError, ValueError, TypeError, OverflowError):
                # An unreadable retained log still counts toward coverage and must not hold up newer runs.
                tool, tokens, calls, patterns, shares = None, None, None, (0, 0, 0), dict.fromkeys(owners)
            with con:
                con.execute("""UPDATE metric_agent_runs SET started_at=?,finished_at=?,tool=?,tokens=?,tool_calls=?,
                               help_calls=?,dev_calls=?,wait_calls=?,input_tokens=?,cache_read_tokens=?,
                               cache_write_tokens=?,output_tokens=? WHERE log=?""",
                            (start, end, tool, _total(tokens), calls, *patterns, *_split(tokens), str(log)))
                _save_shares(con, log, boundaries, owners, shares)
        else:
            continue
        done += 1
        if done >= batch or time.monotonic() >= deadline:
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
        meta_set(con, BACKFILL, time.time())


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
        meta_set(con, AGY_BACKFILL, time.time())
