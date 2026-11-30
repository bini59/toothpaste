"""Admin-only access to the MCP declarations used by the local agent CLIs."""
from .. import mcp_config


def get_servers(h):
    query = h.query()
    try:
        result = mcp_config.list_servers(query.get("tool", [""])[0], query.get("repo", [""])[0],
                                         claude_local=query.get("claude_local") == ["1"])
    except mcp_config.MCPError as e:
        return h._send(e.status, {"error": str(e)})
    except (OSError, RuntimeError, ValueError):
        return h._send(500, {"error": "CLI 설정 파일을 읽지 못했어요."})
    return h._send(200, result)


def post_servers(h, body):
    fields = ("tool", "repo", "action", "name", "revision")
    if not isinstance(body, dict) or not all(isinstance(body.get(k), str) for k in fields):
        return h._send(400, {"error": "MCP 설정 요청 형식이 올바르지 않아요."})
    patch = body.get("patch", {})
    claude_local = body.get("claude_local", False)
    if not isinstance(claude_local, bool):
        return h._send(400, {"error": "MCP 설정 요청 형식이 올바르지 않아요."})
    if not isinstance(patch, dict):
        return h._send(400, {"error": "MCP 설정을 JSON 객체로 입력해 주세요."})
    try:
        result = mcp_config.update(**{k: body[k] for k in fields}, patch=patch, claude_local=claude_local)
    except mcp_config.MCPError as e:
        return h._send(e.status, {"error": str(e)})
    except (OSError, RuntimeError, ValueError):
        return h._send(500, {"error": "CLI 설정 파일을 저장하지 못했어요."})
    return h._send(200, result)
