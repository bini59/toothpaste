"""Admin-only HTTP access to local skill packages."""

from .. import skills


def _respond(req, operation):
    try:
        result = operation()
    except skills.SkillError as error:
        return req._send(error.status, {"error": str(error)})
    except OSError as error:
        return req._send(409, {"error": f"스킬 파일을 처리할 수 없어요 ({error.strerror})"})
    return req._send(200, result)


def get_skills(req):
    def read():
        params = req.query(keep_blank_values=True)
        if any(len(values) != 1 or not values[0] for values in params.values()):
            raise skills.SkillError("스킬 조회 조건을 확인해 주세요")
        query = {key: values[0] for key, values in params.items()}
        agent, repo = query.get("agent"), query.get("repo")
        if not {"location", "name", "enabled"}.intersection(query):
            return skills.list_skills(agent, repo)
        if not query.get("name") or not query.get("location") or query.get("enabled") not in ("true", "false"):
            raise skills.SkillError("조회할 스킬을 선택해 주세요")
        return skills.read_skill(agent, repo, query["location"], query["name"], query["enabled"] == "true")

    return _respond(req, read)


def post_skills(req, body):
    def change():
        if not isinstance(body, dict) or any(not isinstance(body.get(key), str) for key in ("agent", "location", "name")):
            raise skills.SkillError("변경할 스킬을 선택해 주세요")
        repo = body.get("repo")
        if repo is not None and (not isinstance(repo, str) or not repo):
            raise skills.SkillError("등록된 저장소를 선택해 주세요")
        skills.change_skill(body["agent"], repo, body["location"], body["name"], body)
        return {"ok": True}

    return _respond(req, change)
