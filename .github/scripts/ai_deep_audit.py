#!/usr/bin/env python3
"""Full-codebase AI deep audit runner for MotlySCL (manual workflow_dispatch only).

Zero external dependencies: uses only Python 3 standard library modules.
Reads DEPLOY_API_KEY from the environment without ever printing or logging it.
"""

from __future__ import annotations

import json
import os
import pathlib
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

DEFAULT_MODEL = "deepseek-ai/deepseek-v4.1-flash-1017"
DEFAULT_BASE_URL = "https://api-sf1.deploy.com/api/v1"
DEFAULT_FOCUS = "full-security-and-logic"
DEFAULT_MAX_BYTES = 3_000_000  # 3 MB guard across all collected source + line numbers
DEFAULT_TIMEOUT_SECS = 600
REPORT_FILENAME = "ai-audit-report.md"
GITHUB_SUMMARY_MAX_BYTES = 950_000

FOCUS_DIRECTIVES = {
    "full-security-and-logic": (
        "Perform a full-codebase deep audit covering: (1) Security vulnerabilities "
        "(SSRF, URL/scheme/redirect validation, credential/token storage & zeroization, "
        "IPC/LAN relay auth, command/path injection, CI/CD supply-chain risks), "
        "(2) Memory safety & unsafe/FFI hazards (Win32, macOS objc2, OpenGL/glutin, mmap, "
        "drop order, lifetime/aliasing UB), (3) Concurrency & async correctness (mutex lock "
        "order / AB-BA deadlocks, cancel-safety inside tokio::select!, stale generation races, "
        "channel leaks), and (4) High-impact logic bugs & resource leaks (FD/socket/thread/GPU "
        "texture/memory leaks, decoder panics, error-handling flaws)."
    ),
    "security-only": (
        "Perform a strictly security-focused audit covering: SSRF & redirect handling, "
        "OAuth/token/session handling & secret storage (DPAPI, Secret Service, ChaCha20-Poly1305), "
        "LAN relay & Cast/DLNA exposure, Discord IPC framing, TLS/HTTPS enforcement, "
        "atomic private file writes, parser/decoder untrusted input bounds, unsafe/FFI memory "
        "corruption vectors, and GitHub Actions CI/CD supply-chain / injection / permission risks."
    ),
    "memory-and-concurrency": (
        "Perform a deep memory-safety, concurrency, and resource-lifecycle audit covering: "
        "all unsafe/FFI blocks (Win32, objc2, OpenGL/egui_glow, font_mmap), drop ordering, "
        "audio mutex lock ordering (AB-BA deadlocks), cancel-safety of futures polled in "
        "tokio::select!, generation-counter races, event-loop wake/sleep/occlusion bugs, "
        "and GPU/heap/FD/task/socket resource leaks."
    ),
}

SYSTEM_PROMPT = """\
You are a principal Rust security researcher, systems architect, and CI/CD auditor.
You are auditing the MotlySCL native Rust desktop SoundCloud client and its GitHub Actions workflows.

STRICT RULES:
1. High-signal findings ONLY. Zero generic advice, zero filler, zero praise, zero speculative "might be worth checking" fluff.
2. Every finding MUST be grounded in exact code present in the provided files. Cite the exact relative file path and line numbers (`path:start-end`).
3. Do NOT fabricate files, functions, line numbers, or vulnerabilities. If an area is sound, do not invent findings for it.
4. Respect intentional design invariants:
   - `panic = "unwind"` is intentional for `catch_unwind` decoder recovery.
   - macOS intentionally avoids login Keychain (uses `local:v1:` ChaCha20-Poly1305 with `0600` `secrets.key`).
   - Discord IPC `"nonce"` is a JSON-RPC correlation ID, not a cryptographic nonce.
5. Group findings by severity: `Critical`, `High`, `Medium`, `Low`.
6. For each finding provide:
   - **Title & Severity**
   - **Location**: exact `path:line` (and symbol name)
   - **Root Cause & Exploit / Failure Scenario**: concrete trace through the code
   - **Concrete Fix**: exact code or workflow change required
7. End with a brief prioritized remediation table (Severity | Location | Summary).
"""


def validate_https_base_url(raw: str) -> str:
    url = raw.strip().rstrip("/")
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https" or not parsed.netloc or parsed.username or parsed.password:
        raise ValueError(
            "AUDIT_BASE_URL must be a valid https:// URL without embedded credentials."
        )
    if any(ch.isspace() for ch in url):
        raise ValueError("AUDIT_BASE_URL must not contain whitespace.")
    return url


def file_priority(rel_posix: str) -> tuple[int, str]:
    """Order security/concurrency/FFI/CI files ahead of large UI/translation tables."""
    if rel_posix.startswith(".github/workflows/"):
        return (0, rel_posix)
    if rel_posix in ("desktop/Cargo.toml", "desktop/build.rs"):
        return (1, rel_posix)
    if rel_posix.startswith(("desktop/src/platform/", "desktop/src/api/", "desktop/src/cast/")):
        return (2, rel_posix)
    if rel_posix.startswith(("desktop/src/audio/", "desktop/src/presence/")):
        return (3, rel_posix)
    if rel_posix in (
        "desktop/src/config.rs",
        "desktop/src/main.rs",
        "desktop/src/updater.rs",
        "desktop/src/history.rs",
        "desktop/src/library_cache.rs",
    ):
        return (4, rel_posix)
    if rel_posix.startswith("desktop/src/i18n/"):
        return (9, rel_posix)
    return (5, rel_posix)


def collect_source_files(repo_root: pathlib.Path, max_bytes: int) -> tuple[str, list[str], list[str], int]:
    candidates: list[pathlib.Path] = []
    seen: set[pathlib.Path] = set()

    def add_path(path: pathlib.Path) -> None:
        if not path.is_file() or path.is_symlink():
            return
        resolved = path.resolve()
        if repo_root not in resolved.parents and resolved != repo_root:
            return
        if resolved in seen:
            return
        seen.add(resolved)
        candidates.append(resolved)

    for p in sorted((repo_root / "desktop" / "src").rglob("*.rs")):
        add_path(p)
    for rel in ("desktop/build.rs", "desktop/Cargo.toml"):
        add_path(repo_root / rel)
    for p in sorted((repo_root / ".github" / "workflows").glob("*.yml")):
        add_path(p)

    candidates.sort(key=lambda p: file_priority(p.relative_to(repo_root).as_posix()))

    chunks: list[str] = []
    included: list[str] = []
    skipped: list[str] = []
    total_bytes = 0

    for path in candidates:
        rel = path.relative_to(repo_root).as_posix()
        raw = path.read_bytes()
        if b"\x00" in raw:
            skipped.append(f"{rel} (binary)")
            continue
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            skipped.append(f"{rel} (non-UTF-8)")
            continue

        lines = text.splitlines()
        numbered = "\n".join(f"{idx}: {line}" for idx, line in enumerate(lines, start=1))
        block = (
            f"=== FILE: {rel} ({len(lines)} lines, {len(raw)} bytes) ===\n"
            f"{numbered}\n"
            f"=== END FILE: {rel} ===\n\n"
        )
        block_bytes = len(block.encode("utf-8"))
        if total_bytes + block_bytes > max_bytes:
            skipped.append(f"{rel} ({len(raw)} bytes, exceeded {max_bytes}-byte total guard)")
            continue

        chunks.append(block)
        included.append(rel)
        total_bytes += block_bytes

    return "".join(chunks), included, skipped, total_bytes


def request_audit(
    base_url: str,
    api_key: str,
    model: str,
    focus: str,
    bundle: str,
    included_count: int,
    skipped: list[str],
    timeout_secs: int,
) -> tuple[str, dict[str, object]]:
    focus_text = FOCUS_DIRECTIVES.get(focus, FOCUS_DIRECTIVES[DEFAULT_FOCUS])
    skipped_note = (
        "None." if not skipped else "Skipped due to binary/size guard:\n- " + "\n- ".join(skipped)
    )
    user_prompt = (
        f"Audit focus: `{focus}`\n"
        f"{focus_text}\n\n"
        f"Collected files: {included_count}\n"
        f"Skipped files: {skipped_note}\n\n"
        f"Below is the complete collected codebase with 1-based line numbers:\n\n"
        f"{bundle}"
    )

    payload = {
        "model": model,
        "temperature": 0.1,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": user_prompt},
        ],
    }
    body = json.dumps(payload).encode("utf-8")
    endpoint = f"{base_url}/chat/completions"

    req = urllib.request.Request(
        endpoint,
        data=body,
        method="POST",
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json",
            "User-Agent": "MotlySCL-AI-Deep-Audit/1.0",
        },
    )

    try:
        with urllib.request.urlopen(req, timeout=timeout_secs) as resp:
            resp_raw = resp.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as exc:
        err_snippet = ""
        try:
            err_snippet = exc.read().decode("utf-8", errors="replace")[:500].strip()
        except Exception:
            err_snippet = ""
        raise RuntimeError(
            f"Audit API request failed with HTTP {exc.code} ({exc.reason})."
            + (f" Response snippet: {err_snippet}" if err_snippet else "")
        ) from None
    except urllib.error.URLError as exc:
        raise RuntimeError(f"Audit API network error: {exc.reason}") from None

    try:
        parsed = json.loads(resp_raw)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"Audit API returned invalid JSON: {exc}") from None

    choices = parsed.get("choices")
    if not isinstance(choices, list) or not choices:
        raise RuntimeError("Audit API response missing non-empty 'choices'.")

    first = choices[0] if isinstance(choices[0], dict) else {}
    message = first.get("message") if isinstance(first.get("message"), dict) else {}
    content = message.get("content")
    if not isinstance(content, str) or not content.strip():
        raise RuntimeError("Audit API response contained empty message content.")

    meta: dict[str, object] = {
        "finish_reason": first.get("finish_reason", "unknown"),
        "usage": parsed.get("usage") if isinstance(parsed.get("usage"), dict) else {},
    }
    return content.strip(), meta


def format_report(
    content: str,
    model: str,
    focus: str,
    included: list[str],
    skipped: list[str],
    bundle_bytes: int,
    elapsed_secs: float,
    meta: dict[str, object],
) -> str:
    sha = os.environ.get("GITHUB_SHA", "local")[:12]
    ref = os.environ.get("GITHUB_REF_NAME", "local")
    usage = meta.get("usage") if isinstance(meta.get("usage"), dict) else {}
    prompt_toks = usage.get("prompt_tokens", "n/a")
    completion_toks = usage.get("completion_tokens", "n/a")
    total_toks = usage.get("total_tokens", "n/a")
    finish_reason = meta.get("finish_reason", "unknown")

    lines = [
        "# MotlySCL AI Deep Audit Report",
        "",
        f"- **Ref / Commit:** `{ref}` (`{sha}`)",
        f"- **Model:** `{model}`",
        f"- **Focus:** `{focus}`",
        f"- **Files Audited:** `{len(included)}` (`{bundle_bytes:,}` bytes with line numbers)",
        f"- **Files Skipped:** `{len(skipped)}`",
        f"- **Duration:** `{elapsed_secs:.1f}s` · **Finish Reason:** `{finish_reason}`",
        f"- **Token Usage:** prompt=`{prompt_toks}`, completion=`{completion_toks}`, total=`{total_toks}`",
        "",
    ]
    if skipped:
        lines.append("<details><summary>Skipped files</summary>\n")
        for item in skipped:
            lines.append(f"- `{item}`")
        lines.append("\n</details>\n")
    lines.append("---\n")
    lines.append(content)
    lines.append("")
    return "\n".join(lines)


def write_step_summary(report: str) -> None:
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY", "").strip()
    if not summary_path:
        return
    encoded = report.encode("utf-8")
    if len(encoded) > GITHUB_SUMMARY_MAX_BYTES:
        trimmed = encoded[:GITHUB_SUMMARY_MAX_BYTES].decode("utf-8", errors="ignore")
        trimmed += (
            "\n\n---\n> Output truncated for GitHub Step Summary limit. "
            f"Download the full `{REPORT_FILENAME}` workflow artifact.\n"
        )
        out = trimmed
    else:
        out = report
    with open(summary_path, "a", encoding="utf-8") as fh:
        fh.write(out)


def main() -> int:
    api_key = os.environ.get("DEPLOY_API_KEY", "").strip()
    if not api_key:
        print(
            "ERROR: DEPLOY_API_KEY environment variable is missing or empty. "
            "Configure repository secret DEPLOY_API_KEY before running this workflow.",
            file=sys.stderr,
        )
        return 1

    model = os.environ.get("AUDIT_MODEL", DEFAULT_MODEL).strip() or DEFAULT_MODEL
    raw_base_url = os.environ.get("AUDIT_BASE_URL", DEFAULT_BASE_URL).strip() or DEFAULT_BASE_URL
    focus = os.environ.get("AUDIT_FOCUS", DEFAULT_FOCUS).strip() or DEFAULT_FOCUS
    if focus not in FOCUS_DIRECTIVES:
        print(
            f"ERROR: Unsupported AUDIT_FOCUS '{focus}'. Allowed: {', '.join(FOCUS_DIRECTIVES)}",
            file=sys.stderr,
        )
        return 1

    try:
        base_url = validate_https_base_url(raw_base_url)
    except ValueError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    try:
        max_bytes = int(os.environ.get("AUDIT_MAX_BYTES", str(DEFAULT_MAX_BYTES)))
        timeout_secs = int(os.environ.get("AUDIT_TIMEOUT_SECS", str(DEFAULT_TIMEOUT_SECS)))
    except ValueError:
        print("ERROR: AUDIT_MAX_BYTES and AUDIT_TIMEOUT_SECS must be integers.", file=sys.stderr)
        return 1

    repo_root = pathlib.Path.cwd().resolve()
    bundle, included, skipped, bundle_bytes = collect_source_files(repo_root, max_bytes)
    if not included:
        print("ERROR: No source files matched audit patterns.", file=sys.stderr)
        return 1

    print(
        f"Starting AI deep audit: model={model}, focus={focus}, "
        f"files={len(included)}, skipped={len(skipped)}, payload_bytes={bundle_bytes:,}"
    )

    started = time.monotonic()
    try:
        content, meta = request_audit(
            base_url=base_url,
            api_key=api_key,
            model=model,
            focus=focus,
            bundle=bundle,
            included_count=len(included),
            skipped=skipped,
            timeout_secs=timeout_secs,
        )
    except RuntimeError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    elapsed = time.monotonic() - started
    report = format_report(
        content=content,
        model=model,
        focus=focus,
        included=included,
        skipped=skipped,
        bundle_bytes=bundle_bytes,
        elapsed_secs=elapsed,
        meta=meta,
    )

    report_path = repo_root / REPORT_FILENAME
    report_path.write_text(report, encoding="utf-8")
    write_step_summary(report)
    print(f"Audit complete in {elapsed:.1f}s. Report written to {REPORT_FILENAME}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
