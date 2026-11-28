# Security Policy / 安全策略

## Supported Versions / 支持的版本

Only the latest stable release of NextMail receives security fixes.

仅当前最新的 NextMail 正式版本接收安全修复。

## Reporting a Vulnerability / 报告安全漏洞

Please **do not** open a public GitHub issue for suspected security vulnerabilities.

请**不要**通过公开的 GitHub Issue 报告疑似安全漏洞。

Instead, report vulnerabilities privately through GitHub Security Advisories:

请通过 GitHub 私有安全通告渠道提交报告：

- https://github.com/nextmail-dev/nextmail/security/advisories/new

### What to Include / 报告建议包含的内容

- Affected NextMail version and operating system (Windows / macOS / Linux)
- Reproduction steps or a minimal proof of concept (for HTML/CSS sanitization issues, a sanitized sample `.eml` is especially helpful)
- Impact assessment (e.g., sandbox escape, script execution, credential leak, TLS bypass, arbitrary file access, updater integrity bypass)

### Security Boundaries / 安全边界说明

NextMail enforces strict desktop security boundaries including:

- System-trusted TLS certificate and hostname verification without ignore-certificate bypasses
- Rust-side HTML/CSS sanitization rendered inside a restricted sandboxed iframe without scripts, forms, same-origin, or top-navigation capabilities
- Remote images blocked by default and loaded with `no-referrer` only on explicit user opt-in
- OS keychain storage for account credentials and redacted diagnostic logging
- Minisign-verified updater artifacts

We aim to acknowledge reports within 5 business days and coordinate fixes before public disclosure.
