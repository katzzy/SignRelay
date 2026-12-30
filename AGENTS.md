# SignRelay 仓库开发约定

适用于整个仓库。SignRelay 是面向 Windows、macOS 和 Linux 的纯 CLI 工具。用户在可信终端完成一次配置后，普通 Git 客户端应能在无桌面、无 TTY 的环境中自动完成 OpenPGP 签名。

## 开始工作

1. 运行 `git status --short --branch`，检查与任务相关的现有差异。保留用户未提交的修改，避免顺手重构无关模块。
2. 修改签名、凭据或代理前阅读 [安全模型](./SECURITY.md)。修改命令或输出前阅读 [CLI 契约](./docs/cli.md) 和 [响应 Schema](./docs/response.schema.json)。安装与恢复行为见 [运维指南](./docs/operations.md)。
3. 先确认现有行为和复现方式。修复缺陷时添加能复现原问题的回归测试。新增平台分支时明确其他平台的行为。

## 代码边界

使用 Rust 2024，最低 Rust 版本以根目录 [Cargo.toml](./Cargo.toml) 为准。保持稳定版工具链可用。代码、命令帮助、错误消息和提交标题沿用英文，默认用中文向仓库维护者说明变更。

| 位置 | 职责 |
| --- | --- |
| [src/main.rs](./src/main.rs) | 参数解析、终端输入、命令调度、超时和输出格式 |
| [core/src/lib.rs](./core/src/lib.rs) | 共享错误与退出码、凭据配置、状态存储和锁 |
| [gpg.rs](./core/src/gpg.rs) 与 [process.rs](./core/src/process.rs) | 密钥选择、签名与验签、子进程和管道 |
| [vault.rs](./core/src/vault.rs) 与 [agent.rs](./core/src/agent.rs) | 系统凭据库和内存代理。平台 IPC 分别在 windows.rs 和 unix.rs |
| [git.rs](./core/src/git.rs) 与 [install/](./core/src/install/) | Git 托管配置、用户级安装、PATH 注册和回滚 |

优先复用现有核心模块。平台专用依赖放在 [core/Cargo.toml](./core/Cargo.toml) 对应的目标条件下。新增 `unsafe` 代码时说明安全前提、资源所有权和释放方式。依赖变更要检查并提交对应的 [Cargo.lock](./Cargo.lock)，避免无关升级。

## 必须保持的行为

- **静默签名**。交互只出现在用户发起的配置或解锁流程。自动签名不得弹窗、等待密码、启动桌面会话或回退为未签名提交。保留超时、输入大小限制和子进程清理。默认签名时限为 15 秒。
- **凭据保护**。由 GnuPG 执行签名。注册时清除目标密钥缓存并完成真实试签和验签，核对完整指纹。密码只通过受控输入或私有管道传递，不写入命令行参数、环境变量、明文文件、日志、错误或 JSON。签名时不得自动切换凭据后端。
- **代理隔离**。保留本地连接身份校验、访问控制和消息长度限制。代理只提供签名和生命周期操作，禁止导出密码。不能将仓库级启用视为同一系统账户内的安全隔离。
- **协议兼容**。区分 Git 桥接、直接签名和管理命令。签名原文按字节传递，标准输出只写签名，Git 状态写入约定通道。锁定时仍能验签。新增 Git 参数模式必须显式匹配，不能把任意参数透传给 GPG。
- **第三方集成**。保持 `--json` 响应结构、错误标识和退出码稳定。新增字段优先做向后兼容扩展。破坏性变化必须说明版本和迁移方式。CLI 是公开接口，内部存储与 IPC 协议无需向第三方暴露。
- **可逆配置**。`install` 管理程序与 PATH，`init` 管理签名配置。默认只启用当前仓库，全局修改需要显式 `--global`。使用受管 include 和绝对路径，避免修改 Git Hooks 或用户 GnuPG 配置。Unix 仅在显式指定 `--configure-shell` 时编辑启动文件。重复执行不能添加重复项，遇到用户修改或所有权冲突时保留原内容并报告。
- **卸载边界**。区分停用、锁定、忘记凭据和卸载。只移除本工具管理的文件和 PATH 项。普通卸载保留持久化凭据，`--purge` 仅清除当前 GnuPG 命名空间的登记凭据。任何路径都不应删除用户私钥。

## 验证

在仓库根目录运行。Rust 代码变更的基础检查如下。

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked
```

按改动补充以下验证。完整环境要求见 [开发与发布指南](./docs/development.md)，自动化检查见 [CI](./.github/workflows/ci.yml)。

| 改动 | 验证重点 |
| --- | --- |
| 签名、Git、凭据、代理或安装 | 构建后运行 `python tests/e2e.py`，必要时使用 `python3`。验证真实提交和标签、错误密码、锁定、超时、并发、代理崩溃恢复及配置还原 |
| Git 参数或 CLI 接口 | 增加成功和拒绝用例，核对 stdout、stderr、退出码和 JSON 契约 |
| 安装与 PATH | 覆盖首次安装、重复安装、升级、并发更改、保留原有项和卸载。检查 `install --check` 不写入状态 |
| 依赖或工具链 | 运行 `cargo +1.88.0 check --locked --workspace` 和 `cargo deny check advisories licenses sources`。最低版本变化时同步 CI 和文档 |
| 文档或工作流 | 核对链接、命令和实现。工作流变更用 `actionlint` 检查。纯文档变更无需重跑签名测试 |

使用 [tests/e2e.py](./tests/e2e.py) 创建的临时仓库、独立 HOME、GNUPGHOME、SIGNRELAY_HOME 和短期测试密钥。用 `TEST_GPG` 指定 GPG 绝对路径。对真实后端设置 `TEST_BACKEND` 时使用一次性账户或隔离的测试凭据库。Windows 注册表测试使用临时子键。不得为了测试而更改开发者真实的 Git 配置、密钥、PATH、启动文件或代理会话。

跨平台改动应检查受影响目标。交叉编译只能确认编译兼容性，原生凭据库、权限和进程行为需要在对应系统验证。交付时区分已通过、未执行和失败的检查，并说明原因。

## 文档、提交与发布

- 面向用户的功能同步更新 [英文 README](./README.md)、[中文 README](./README.zh-CN.md) 和 [CHANGELOG](./CHANGELOG.md)。按影响更新接口、运维或安全文档。开发流程变化时同步维护本文件。
- 用户要求提交时，按任务范围暂存文件，检查 `git diff --cached --stat` 和 `git diff --cached --check`。使用 Conventional Commits，例如 `feat(cli): add per-user installation`、`fix(agent): close inherited handles` 或 `docs: document signing setup`。
- 保留仓库现有签名设置。清理或覆盖 `dist/`、`target/` 前，用 `git config --get gpg.openpgp.program` 检查当前签名程序是否位于其中。签名失败时排查原因，不得关闭签名绕过错误。签名提交后运行 `git verify-commit HEAD`。
- 仅在用户要求或授权时推送、打标签或发布。推送前确认分支与远端，推送后核对远端提交。不要提交构建产物、个人配置、凭据或测试密钥。
- 发布遵循 [发布工作流](./.github/workflows/release.yml)。版本标签必须与工作区版本一致。使用 [打包脚本](./scripts/package.py) 生成归档、校验和与 SBOM。GitHub Release 默认生成草稿，正式发布前检查各平台产物和测试结果。
