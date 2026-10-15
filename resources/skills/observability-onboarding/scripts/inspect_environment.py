#!/usr/bin/env python3
"""Read-only inventory of this execution context; never installs or probes a network.

Python 3.9+. PATH presence is not proof of version, authorization, or service health.
Run only in the intended, authorized target environment. Paths are opt-in.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import shutil
import sys
from typing import Any, Dict

COMMANDS = (
    "python3", "python", "uv", "pip", "node", "npm", "npx", "pnpm",
    "git", "curl", "jq", "docker", "podman", "java", "mvn",
    "kubectl", "helm", "bash", "pwsh", "powershell",
)


def inventory(include_paths: bool = False) -> Dict[str, Any]:
    commands: Dict[str, Any] = {}
    for name in COMMANDS:
        path = shutil.which(name)
        entry: Dict[str, Any] = {"found_on_path": path is not None}
        if include_paths and path is not None:
            entry["path"] = path
        commands[name] = entry
    return {
        "schema_version": "1.0",
        "observed_at": datetime.now(timezone.utc).isoformat(),
        "scope": "current_process_environment_only",
        "os": {"system": platform.system(), "release": platform.release(),
               "architecture": platform.machine()},
        "python": {"version": platform.python_version(),
                   "implementation": platform.python_implementation()},
        "indicators": {"dockerenv_file_present": Path("/.dockerenv").is_file(),
                       "posix": os.name == "posix"},
        "commands": commands,
        "not_checked": ["target_environment_identity", "installed_skills", "tool_registration",
                        "command_versions", "service_health", "credential_values",
                        "network_reachability", "data_source_access", "permission_scope"],
        "notes": ["No commands executed; no files changed; no network requests made.",
                  "A command on PATH may be incompatible or unauthorized.",
                  "A container marker is an indicator, not a reliable container identity.",
                  "Do not treat a sandbox inventory as evidence about another machine."],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--include-paths", action="store_true",
                        help="Include executable paths, which can reveal local directory names.")
    args = parser.parse_args()
    try:
        print(json.dumps(inventory(args.include_paths), ensure_ascii=False, indent=2))
        return 0
    except (OSError, RuntimeError) as exc:
        print("Environment inventory failed: " + type(exc).__name__, file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
