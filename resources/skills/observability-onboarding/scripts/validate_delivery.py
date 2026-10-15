#!/usr/bin/env python3
"""Static checker for observability-analysis deliveries, not a live verifier.

Python 3.9+, standard library only. This validates the restricted file contract
bundled with observability-onboarding; it does not implement general YAML parsing,
prove evidence authenticity, run queries, scan all secrets, or install anything.
Exit status: 0 = no static errors (possibly DRAFT), 1 = errors, 2 = CLI failure.
"""
from __future__ import annotations

import argparse
from datetime import datetime
import json
import math
from pathlib import Path
import re
import sys
from typing import Any, Dict, List, Optional

REQUIRED_FILES = (
    "SKILL.md", "README.md", "readiness.json", "dependency-lock.json",
    "references/environment.md", "references/data-sources.json",
    "references/query-playbook.md", "references/report-format.md", "tests/acceptance.json",
)
SOURCE_STATES = {"VALIDATED_LIVE", "VALIDATED_OFFLINE", "DOCUMENTED_UNTESTED", "BLOCKED", "ABSENT"}
TOP_STATES = {"READY", "LIMITED", "DRAFT", "BLOCKED"}
PLACEHOLDER = re.compile(r"\{\{[A-Za-z][A-Za-z0-9_ /:.-]*\}\}")
PRIVATE_KEY = re.compile(r"-----BEGIN (?:RSA |EC |DSA |OPENSSH )?PRIVATE KEY-----")
MAX_TEXT_BYTES = 2_000_000


def nonempty(value: Any) -> bool:
    return isinstance(value, str) and bool(value.strip())


def references(value: Any) -> bool:
    return isinstance(value, list) and bool(value) and all(nonempty(x) for x in value)


def aware_timestamp(value: Any) -> bool:
    if not nonempty(value):
        return False
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return parsed.tzinfo is not None
    except ValueError:
        return False


def positive(value: Any) -> bool:
    return (isinstance(value, (int, float)) and not isinstance(value, bool)
            and value > 0 and (not isinstance(value, float) or math.isfinite(value)))


def obj(value: Any) -> Dict[str, Any]:
    return value if isinstance(value, dict) else {}


def parse_simple_frontmatter(text: str) -> Dict[str, str]:
    """Read only single-line scalar fields used by the supplied template."""
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        raise ValueError("missing opening YAML frontmatter marker")
    try:
        end = next(i for i in range(1, len(lines)) if lines[i].strip() == "---")
    except StopIteration:
        raise ValueError("missing closing YAML frontmatter marker")
    result: Dict[str, str] = {}
    for line in lines[1:end]:
        match = re.match(r"^(name|description):\s*(.*?)\s*$", line)
        if not match:
            continue
        key, value = match.groups()
        if key in result:
            raise ValueError("duplicate " + key)
        if value in {"|", ">", "|-", ">-"}:
            raise ValueError("use a single-line scalar for " + key + " with this checker")
        if value.startswith('"'):
            try:
                value = json.loads(value)
            except (ValueError, TypeError):
                raise ValueError("invalid double-quoted scalar for " + key)
        elif value.startswith("'") and value.endswith("'"):
            value = value[1:-1].replace("''", "'")
        if not isinstance(value, str):
            raise ValueError("non-string " + key)
        result[key] = value
    return result


class Checker:
    def __init__(self, root: Path):
        self.root = root
        self.errors: List[Dict[str, str]] = []
        self.warnings: List[Dict[str, str]] = []

    def error(self, code: str, message: str) -> None:
        self.errors.append({"code": code, "message": message})

    def warn(self, code: str, message: str) -> None:
        self.warnings.append({"code": code, "message": message})

    def read(self, relative: str) -> Optional[str]:
        path = self.root / relative
        if path.is_symlink() or any(p.is_symlink() for p in path.parents if p != self.root.parent):
            self.error("SYMLINK", relative + ": symlinks are not supported by this delivery contract")
            return None
        if not path.is_file():
            self.error("MISSING_FILE", relative + ": required file is missing")
            return None
        try:
            if path.stat().st_size > MAX_TEXT_BYTES:
                self.error("FILE_SIZE", relative + ": exceeds static text inspection size limit")
                return None
            return path.read_text(encoding="utf-8")
        except (OSError, UnicodeError):
            self.error("READ_ERROR", relative + ": cannot read as UTF-8 text")
            return None

    def load_object(self, relative: str) -> Dict[str, Any]:
        text = self.read(relative)
        if text is None:
            return {}
        try:
            value = json.loads(text)
        except ValueError:
            self.error("INVALID_JSON", relative + ": invalid JSON")
            return {}
        if not isinstance(value, dict):
            self.error("OBJECT_REQUIRED", relative + ": expected a JSON object")
            return {}
        return value

    def object_list(self, container: Dict[str, Any], key: str, label: str) -> List[Dict[str, Any]]:
        value = container.get(key)
        if not isinstance(value, list) or not all(isinstance(x, dict) for x in value):
            self.error("LIST_REQUIRED", label + ": expected an array of objects")
            return []
        return value

    def run(self) -> Dict[str, Any]:
        if not self.root.is_dir():
            self.error("NOT_DIRECTORY", "Delivery path must be an existing directory")
            return self.result(None)
        text_files: Dict[str, str] = {}
        for rel in REQUIRED_FILES:
            text = self.read(rel)
            if text is not None:
                text_files[rel] = text
        skill = text_files.get("SKILL.md")
        if skill is not None:
            try:
                frontmatter = parse_simple_frontmatter(skill)
                name = frontmatter.get("name", "")
                description = frontmatter.get("description", "")
                if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", name) or len(name) > 64:
                    self.error("SKILL_NAME", "name must follow the lower-case Agent Skills naming convention")
                if name != self.root.name:
                    self.error("NAME_MISMATCH", "name must match the delivery folder name")
                if not 1 <= len(description) <= 1024:
                    self.error("DESCRIPTION", "description must have 1–1024 characters")
                if len(skill.splitlines()) >= 500:
                    self.warn("LARGE_SKILL", "SKILL.md should stay below 500 lines")
            except ValueError as exc:
                self.error("FRONTMATTER", str(exc))

        readiness = self.load_object("readiness.json")
        sources_obj = self.load_object("references/data-sources.json")
        lock = self.load_object("dependency-lock.json")
        acceptance = self.load_object("tests/acceptance.json")
        status = readiness.get("status")
        if not isinstance(status, str) or status not in TOP_STATES:
            self.error("READINESS_STATUS", "status must be READY, LIMITED, DRAFT, or BLOCKED")
        active = isinstance(status, str) and status in {"READY", "LIMITED"}
        if isinstance(status, str) and status in {"DRAFT", "BLOCKED"}:
            self.warn("NOT_READY", "This package does not claim an operational deployment")
        sources = self.object_list(sources_obj, "sources", "data-sources.sources")
        dependencies = self.object_list(lock, "dependencies", "dependency-lock.dependencies")
        checks = self.object_list(acceptance, "checks", "acceptance.checks")
        ids: List[str] = []
        for source in sources:
            sid = source.get("id")
            if not nonempty(sid):
                self.error("SOURCE_ID", "Every source requires a non-empty id")
                continue
            ids.append(sid)
            if not isinstance(source.get("status"), str) or source.get("status") not in SOURCE_STATES:
                self.error("SOURCE_STATUS", sid + ": invalid status")
        if len(ids) != len(set(ids)):
            self.error("DUPLICATE_SOURCE", "Source ids must be unique")

        scope = obj(readiness.get("accepted_scope"))
        scope_ids = scope.get("source_ids", [])
        if not isinstance(scope_ids, list) or not all(nonempty(x) for x in scope_ids):
            self.error("SCOPE_IDS", "accepted_scope.source_ids must be an array of ids")
            scope_ids = []
        if any(sid not in ids for sid in scope_ids):
            self.error("UNKNOWN_SOURCE", "Accepted scope refers to an unknown source id")

        for check in checks:
            if check.get("status") == "passed" and not references(check.get("evidence_refs")):
                self.error("CHECK_EVIDENCE", str(check.get("id", "check")) + ": passed has no evidence references")
            if active and check.get("required") is True and check.get("status") != "passed":
                self.error("REQUIRED_CHECK", str(check.get("id", "check")) + ": required check has not passed")

        if active:
            for field in ("execution_context",):
                if not nonempty(readiness.get(field)):
                    self.error("EXECUTION_CONTEXT", "An operational declaration requires an execution_context")
            if not aware_timestamp(readiness.get("validated_at")):
                self.error("VALIDATION_TIME", "An operational declaration requires an ISO timestamp with a timezone")
            if readiness.get("skill_loaded") is not True:
                self.error("SKILL_NOT_LOADED", "Generated Skill has not been marked as loaded in the target host")
            if readiness.get("scope_accepted") is not True or not nonempty(readiness.get("scope_evidence")):
                self.error("SCOPE_NOT_ACCEPTED", "The user-approved scope and its evidence must be recorded")
            if not nonempty(scope.get("description")) or not scope_ids or not references(scope.get("capability_ids")):
                self.error("EMPTY_SCOPE", "Accepted scope requires description, source_ids, and capability_ids")
            if not isinstance(scope.get("mode"), str) or scope.get("mode") not in {"live", "offline", "mixed"}:
                self.error("SCOPE_MODE", "Accepted mode must be live, offline, or mixed")
            if status == "READY" and scope.get("mode") != "live":
                self.error("READY_MODE", "This contract labels offline/mixed limited deliveries as LIMITED")
            if status == "LIMITED" and not references(readiness.get("limitations")):
                self.error("LIMITATIONS", "LIMITED must describe its limitations")
            if readiness.get("blockers"):
                self.error("ACTIVE_BLOCKERS", "Move unresolved accepted-scope blockers out of operational status")
            if not references(readiness.get("evidence_refs")):
                self.error("READINESS_EVIDENCE", "Operational status requires evidence references")
            for source in sources:
                sid = str(source.get("id", "unknown"))
                required = source.get("required") is True
                selected = sid in scope_ids
                if required and not selected:
                    self.error("REQUIRED_OUTSIDE_SCOPE", sid + ": a required source is outside the accepted scope")
                if not selected:
                    continue
                mode = source.get("mode")
                expected = "VALIDATED_LIVE" if mode == "live" else "VALIDATED_OFFLINE" if mode == "offline" else None
                if expected is None or source.get("status") != expected:
                    self.error("SOURCE_NOT_VALIDATED", sid + ": selected source has not been validated for its mode")
                if isinstance(scope.get("mode"), str) and scope.get("mode") in {"live", "offline"} and mode != scope.get("mode"):
                    self.error("SOURCE_MODE", sid + ": source mode does not match accepted mode")
                binding = obj(source.get("binding"))
                if binding.get("verified") is not True or not nonempty(binding.get("tool_or_command")) or not nonempty(binding.get("executor_id")):
                    self.error("BINDING", sid + ": missing verified real executor binding")
                if not references(source.get("evidence_refs")) or not aware_timestamp(source.get("validated_at")):
                    self.error("SOURCE_EVIDENCE", sid + ": missing source evidence or validation timestamp")
                handling = obj(source.get("data_handling"))
                if handling.get("model_processing_approved") is not True:
                    self.error("DATA_APPROVAL", sid + ": model data-processing approval is not recorded")
                if mode == "live":
                    auth = obj(source.get("auth"))
                    if auth.get("read_only_enforced") is not True or not nonempty(auth.get("policy_evidence_ref")):
                        self.error("READ_ONLY_POLICY", sid + ": actual read-only enforcement evidence is required")
                    budget = obj(source.get("query_budget"))
                    if budget.get("approved") is not True or not positive(budget.get("max_window_seconds")) or not positive(budget.get("timeout_seconds")):
                        self.error("QUERY_BUDGET", sid + ": approved time-window and timeout bounds are required")
                    if not any(positive(budget.get(key)) for key in ("max_rows", "max_series", "max_response_bytes")):
                        self.error("RESULT_BUDGET", sid + ": at least one result-volume bound is required")
                kind = "live" if mode == "live" else "offline"
                cid = "source_query" if mode == "live" else "offline_data"
                if not any(c.get("id") == cid and c.get("kind") == kind and c.get("source_id") == sid and c.get("status") == "passed" and references(c.get("evidence_refs")) for c in checks):
                    self.error("SOURCE_TEST", sid + ": no passing, correctly typed source acceptance record")

            for dep in dependencies:
                if dep.get("required") is not True:
                    continue
                resolution = obj(dep.get("resolution"))
                if dep.get("verified") is not True or not references(dep.get("evidence")):
                    self.error("DEPENDENCY", str(dep.get("id", "dependency")) + ": required dependency is unverified")
                if not any(nonempty(resolution.get(k)) for k in ("version", "commit", "digest", "schema_fingerprint")):
                    self.error("DEPENDENCY_PIN", str(dep.get("id", "dependency")) + ": missing fixed resolution/fingerprint")
            required_check_kinds = {
                "skill_loaded": {"runtime"}, "dependencies": {"runtime"},
                "scope_enforcement": {"policy", "runtime"}, "secrets": {"static"},
                "scenario": {"offline"} if scope.get("mode") == "offline" else {"live"},
            }
            for cid, kinds in required_check_kinds.items():
                if not any(c.get("id") == cid and c.get("kind") in kinds and c.get("status") == "passed" and references(c.get("evidence_refs")) for c in checks):
                    self.error("ACCEPTANCE_GATE", cid + ": missing passing record of the required evidence type")

        try:
            for path in self.root.rglob("*"):
                rel = str(path.relative_to(self.root))
                if path.is_symlink():
                    self.error("SYMLINK", rel + ": symlink not allowed in this delivery contract")
                    continue
                if not path.is_file():
                    continue
                if path.name == ".env":
                    self.error("SECRET_FILE", rel + ": do not ship a real .env file")
                if path.suffix.lower() not in {".md", ".json", ".txt", ".py", ".sh", ".yaml", ".yml"}:
                    continue
                if path.stat().st_size > MAX_TEXT_BYTES:
                    self.warn("UNSCANNED_FILE", rel + ": too large for text pattern inspection")
                    continue
                try:
                    content = path.read_text(encoding="utf-8")
                except UnicodeError:
                    self.error("TEXT_ENCODING", rel + ": expected UTF-8 text")
                    continue
                if PLACEHOLDER.search(content):
                    (self.error if active else self.warn)("PLACEHOLDER", rel + ": unresolved template marker")
                if PRIVATE_KEY.search(content):
                    self.error("PRIVATE_KEY", rel + ": private-key marker detected; remove the secret")
        except OSError:
            self.error("SCAN_ERROR", "Cannot enumerate or read part of the delivery directory")
        return self.result(status)

    def result(self, status: Any) -> Dict[str, Any]:
        return {
            "static_validation_passed": not self.errors,
            "declared_status": status,
            "live_verification_performed": False,
            "errors": self.errors,
            "warnings": self.warnings,
            "notice": "Static consistency only. Evidence authenticity, live connectivity, runtime behavior, full YAML, and complete secret detection are not verified.",
        }


def validate(root: Path) -> Dict[str, Any]:
    return Checker(root).run()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("delivery", type=Path, help="Generated observability-analysis directory")
    args = parser.parse_args()
    try:
        result = validate(args.delivery)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0 if result["static_validation_passed"] else 1
    except (OSError, RuntimeError) as exc:
        print("Static validation failed to run: " + type(exc).__name__, file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
