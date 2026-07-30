#!/usr/bin/env python3
"""Generate endpoint catalogs from local, intentionally ignored API references.

Place ACIX_API.md, ANIZM_API.md, and OPENANI_API.md at the repository root
before running this maintainer tool. Generated Rust catalogs remain tracked.
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
METHODS = {"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"}
RUST_METHOD = {method: method.title() for method in METHODS}


def rust_string(value: str) -> str:
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def table_cells(line: str):
    """Split a Markdown table row without treating pipes in code spans as cells."""
    line = line.strip().strip("|")
    cells, current, in_code = [], [], False
    for character in line:
        if character == "`":
            in_code = not in_code
            current.append(character)
        elif character == "|" and not in_code:
            cells.append("".join(current).strip())
            current = []
        else:
            current.append(character)
    cells.append("".join(current).strip())
    return cells


def rows(document: str, marker: str):
    reference = ROOT / document
    if not reference.is_file():
        raise FileNotFoundError(
            f"missing ignored API reference {reference}; place a local copy at the repository root"
        )
    text = reference.read_text(encoding="utf-8")
    text = text[text.index(marker) :]
    result = []
    previous_path = None
    for line in text.splitlines():
        if not line.startswith("| `"):
            continue
        cells = table_cells(line)
        if len(cells) < 2:
            continue
        starred_method = "*" in cells[0]
        method_cell = cells[0].replace("`", "").replace("*", "").strip()
        methods = [item for item in re.split(r"\s*[,/]\s*", method_cell) if item]
        if starred_method and methods == ["DELETE"]:
            methods = ["POST"]
        if not methods or any(method not in METHODS for method in methods):
            continue
        path = cells[1].replace("`", "").strip()
        if path == "same":
            if previous_path is None:
                raise ValueError(f"{document}: `same` route has no predecessor")
            path = previous_path
        elif path.startswith("same + "):
            if previous_path is None:
                raise ValueError(f"{document}: `same` route has no predecessor")
            path = previous_path + path.removeprefix("same + ").strip().strip("`")
        else:
            previous_path = path
        for method in methods:
            result.append((method, path, cells[2:]))
    return result


def encoding(input_hint: str, service: str, method: str) -> str:
    hint = input_hint.lower()
    if method in {"GET", "HEAD", "OPTIONS"}:
        if "query" in hint or "filter" in hint or (";" in hint and "html" in hint):
            return "Query"
        return "None"
    if "multipart" in hint or "file" in hint or "upload" in hint and "dto" not in hint:
        return "Multipart"
    if "json" in hint:
        return "Json"
    if "query" in hint or "filter" in hint:
        return "Query"
    if hint in {"—", "-", ""}:
        return "None"
    if service == "anizm":
        return "Form"
    if "dto" in hint or "{" in hint or "body" in hint:
        return "Json"
    return "Dynamic"


def response_hint(input_hint: str, description: str, path: str, service: str) -> str:
    text = f"{input_hint} {description}".lower()
    if "stream" in text or "sse" in text or path.endswith("/sse") or "ai-search" in path:
        return "Stream"
    if any(word in text for word in ("html", "xml", "javascript", "text")):
        return "Text"
    if service in {"animecix", "openanime"}:
        return "Auto"
    if any(token in path for token in ("searchAnime", "/notifications", "/video/", "/translator/")):
        return "Auto"
    return "Auto"


def acix_auth(path: str, method: str) -> str:
    if path.startswith("http"):
        return "External"
    if path.startswith("/api/v1/"):
        return "Session" if path == "/api/v1/media/import" else "Token"
    public_auth = (
        "/secure/auth/login",
        "/secure/auth/register",
        "/secure/auth/password/",
        "/secure/auth/email/verify/resend",
        "/secure/auth/social/",
        "/secure/recaptcha/verify",
        "/secure/contact-page",
    )
    if any(path.startswith(prefix) for prefix in public_auth):
        return "Xsrf"
    optional_get = {
        "/secure/bootstrap-data?original_url={url}",
        "/secure/calendar",
        "/secure/homepage/lists-guests",
        "/secure/live-events/list",
        "/secure/translators",
    }
    if method == "GET" and (path in optional_get or path.startswith("/secure/search/")):
        return "OptionalSession"
    return "Session"


def anizm_auth(value: str, method: str) -> str:
    value = value.lower()
    if "public+csrf" in value:
        return "Xsrf"
    if "public" in value and "session" not in value and "role" not in value:
        return "Public"
    if "session" in value or "role" in value or "admin" in value or "owner" in value:
        return "Session"
    return "Public"


def open_auth(value: str) -> str:
    value = value.lower()
    if value == "none":
        return "None"
    if value == "gateway":
        return "Gateway"
    if value == "optional":
        return "OptionalUser"
    return "User"


def canonical_acix(path: str) -> str:
    if path.startswith("http") or path.startswith("/api/v1/") or path.startswith("/secure/"):
        return path
    return "/secure" + (path if path.startswith("/") else "/" + path)


def key(method: str, path: str) -> str:
    return f"{method} {path}"


def generate(name: str, entries):
    seen = set()
    lines = [
        "//! Generated by `scripts/generate-endpoint-catalogs.py`.",
        "//! Do not edit route entries by hand.",
        "",
        "use crate::http::{EndpointAuth, EndpointSpec, HttpMethod, RequestEncoding, ResponseHint};",
        "",
        "pub const ENDPOINTS: &[EndpointSpec] = &[",
    ]
    for method, path, auth, request, response, description in entries:
        identity = key(method, path)
        if identity in seen:
            continue
        seen.add(identity)
        lines.extend(
            [
                "    EndpointSpec::new(",
                f"        {rust_string(identity)},",
                f"        HttpMethod::{RUST_METHOD[method]},",
                f"        {rust_string(path)},",
                f"        EndpointAuth::{auth},",
                f"        RequestEncoding::{request},",
                f"        ResponseHint::{response},",
                f"        {rust_string(description)},",
                "    ),",
            ]
        )
    lines.extend(["];", ""])
    target = ROOT / "src" / name / "endpoints.rs"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("\n".join(lines), encoding="utf-8")
    print(f"{target.relative_to(ROOT)}: {len(seen)} endpoints")


def main():
    acix = []
    public = [
        ("GET", "/api/v1/titles", "Paginated titles"),
        ("GET", "/api/v1/titles/{id}", "Title detail"),
        ("GET", "/api/v1/search/{query}", "Catalog search"),
        ("GET", "/api/v1/translators", "Translator templates"),
        ("GET", "/api/v1/videos", "Paginated videos"),
        ("GET", "/api/v1/lists", "Visible lists"),
        ("GET", "/api/v1/news", "Paginated news"),
        ("GET", "/api/v1/calendar", "Release calendar"),
        ("GET", "/api/v1/value-lists/{names}", "Named value lists"),
        ("POST", "/api/v1/media/import", "Import TMDB media"),
    ]
    for method, path, description in public:
        acix.append(
            (
                method,
                path,
                acix_auth(path, method),
                "Json" if method == "POST" else "Query",
                "Auto",
                description,
            )
        )
    for method, path, cells in rows("ACIX_API.md", "## Complete web-client route inventory"):
        path = canonical_acix(path)
        input_hint = cells[0] if cells else ""
        description = cells[1] if len(cells) > 1 else ""
        acix.append(
            (
                method,
                path,
                acix_auth(path, method),
                encoding(input_hint, "animecix", method),
                response_hint(input_hint, description, path, "animecix"),
                description,
            )
        )
    # Keep route spellings that are documented in earlier contract tables as
    # aliases even when the generated inventory uses a different placeholder.
    for method, path, cells in rows("ACIX_API.md", "## Contents"):
        path = canonical_acix(path)
        input_hint = cells[0] if cells else ""
        description = cells[-1] if cells else "Documented AnimeciX route"
        acix.append(
            (
                method,
                path,
                acix_auth(path, method),
                encoding(input_hint, "animecix", method),
                response_hint(input_hint, description, path, "animecix"),
                description,
            )
        )
    generate("animecix", acix)

    anizm = []
    for method, path, cells in rows("ANIZM_API.md", "## Complete client-visible route inventory"):
        input_hint = cells[0] if cells else ""
        auth_hint = cells[1] if len(cells) > 1 else "Public"
        description = cells[2] if len(cells) > 2 else ""
        anizm.append(
            (
                method,
                path,
                anizm_auth(auth_hint, method),
                encoding(input_hint, "anizm", method),
                response_hint(input_hint, description, path, "anizm"),
                description,
            )
        )
    generate("anizm", anizm)

    openani = []
    for method, path, cells in rows("OPENANI_API.md", "## Complete client-visible HTTP inventory"):
        input_hint = cells[0] if cells else ""
        auth_hint = cells[1] if len(cells) > 1 else "Gateway"
        description = cells[2] if len(cells) > 2 else ""
        openani.append(
            (
                method,
                path,
                open_auth(auth_hint),
                encoding(input_hint, "openanime", method),
                response_hint(input_hint, description, path, "openanime"),
                description,
            )
        )
    for method, path, cells in rows("OPENANI_API.md", "## Contents"):
        input_hint = cells[0] if cells else ""
        description = cells[-1] if cells else "Documented OpenAnime route"
        # Supplemental aliases mirror the auth of their route family.
        auth = "None" if path == "/session/init" else (
            "User" if (
                method != "GET"
                or path.startswith("/user/") and not path.endswith(("/followers", "/following"))
                or path.startswith("/fansub/") and path.endswith("/members")
            ) else "Gateway"
        )
        openani.append(
            (
                method,
                path,
                auth,
                encoding(input_hint, "openanime", method),
                response_hint(input_hint, description, path, "openanime"),
                description,
            )
        )
    generate("openanime", openani)


if __name__ == "__main__":
    main()
