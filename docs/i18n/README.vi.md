<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale là agent lập trình mã nguồn mở viết bằng Rust, dùng được trong ứng dụng desktop hoặc trong terminal. Bạn có thể chọn mô hình trên máy chủ hoặc máy cục bộ, chia việc cho nhiều agent rồi xem lại kết quả.**

Tải [ứng dụng desktop](https://codewhale.net/install#desktop) cho macOS (Apple silicon hoặc Intel) hoặc Linux x64, hoặc cài ứng dụng terminal trên macOS hay Linux bằng lệnh sau (trên Windows x64, dùng winget; xem [Cài đặt](#cài-đặt)):

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

[![Latest release](https://img.shields.io/github/v/release/codewhale-hq/Codewhale?label=release)](https://github.com/codewhale-hq/Codewhale/releases/latest)
[![CI](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml/badge.svg)](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml)
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![crates.io](https://img.shields.io/crates/v/codewhale-cli?label=crates.io)](https://crates.io/crates/codewhale-cli)
[![npm](https://img.shields.io/npm/v/codewhale?label=npm)](https://www.npmjs.com/package/codewhale)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](../../LICENSE)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/37gfS3ksug)

[Trang web](https://codewhale.net) · [Tài liệu](../README.md) · [Nhật ký thay đổi](../../CHANGELOG.md) · [Đóng góp](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<sub>Bản dịch này là bản nháp do máy dịch và chưa được người bản ngữ xem lại.</sub>

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 trong terminal sau một tác vụ thật trên StepFun (step-5): sửa ls.py, chờ phê duyệt trước khi chạy python3 -m unittest -v test_ls.py, chạy 2 bài kiểm thử đạt và báo cáo kết quả.">

<sub>Phiên làm việc thật trên bản phát hành Codewhale v0.10.5 (fbfb04730783) chạy step-5 trên StepFun ở chế độ Accept Edits.</sub>

</div>

## Điểm mới trong bản dòng lệnh 0.10.6

- **Tìm mô hình ngoại tuyến** — `codewhale models --search "hy4.1 flash"`
- **Xem các cuộc trò chuyện và tác nhân** — `F6` · `/view`
- **Lưu mô hình của tác nhân theo vai trò** — `/fleet workers` → `S`
- **Xem chi phí nén ngữ cảnh và lỗi công cụ** — `codewhale stats`
- **Bật hoặc tắt Computer Use** — `/plugin` → **Computer Use**
- **Chuyển tài khoản ChatGPT** — `/connect openai-codex`

[Lưu ý khi nâng cấp và các vấn đề đã biết](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## Cài đặt

### Ứng dụng desktop

Codewhale Desktop được phát hành dưới dạng ảnh đĩa đã ký và notarize cho macOS (Apple silicon hoặc Intel), và dưới dạng gói apt hoặc AppImage cho Linux x64. Tải về từ [codewhale.net/install](https://codewhale.net/install#desktop). Ứng dụng có engine riêng nên không cần ứng dụng terminal, và không thêm lệnh `codewhale` vào terminal của bạn. Codewhale Desktop không có bản tải cho Windows. Trên Windows, hãy cài ứng dụng terminal.

### Ứng dụng terminal

Tập lệnh cài đặt ở trên đặt `codewhale` đã xác minh checksum cùng bí danh ngắn `codew` vào `~/.local/bin` trên macOS và Linux. Nếu shell báo `command not found`, hãy thêm `~/.local/bin` vào `PATH` ([chi tiết](../INSTALL.md#put-it-on-your-path)). Nếu cài trực tiếp, dùng `codewhale update --check` để kiểm tra bản cập nhật và `codewhale update` để cài. Nếu cài qua trình quản lý gói, hãy dùng chính trình đó để cập nhật.

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

Tệp nhị phân dựng sẵn hỗ trợ Linux, macOS và Windows (x64 và arm64).
**Chưa thử nghiệm 0.10.6 trên thiết bị thật chạy Windows trên ARM hoặc Windows 10 đời đầu (phiên bản 1607).** Trên Windows ARM64, dùng npm với Node.js bản ARM64 gốc.
Scoop, Nix, Homebrew trên Linux, Android/Termux (bản xem trước) và tải thủ công có trong [docs/INSTALL.md](../INSTALL.md); ảnh container có trong [docs/DOCKER.md](../DOCKER.md). Chỉ dùng một phương thức cài đặt trên mỗi máy để hai tệp nhị phân không che khuất nhau trên `PATH`.

## Bắt đầu nhanh

Trong ứng dụng desktop, chọn thư mục bạn muốn làm việc, chọn Trust folder khi Codewhale hỏi liệu nó có được làm việc với các tệp trong thư mục đó, kết nối một nhà cung cấp mô hình bằng khóa API hoặc chọn Ollama khi Ollama đang chạy trên máy của bạn, rồi nhập tác vụ vào ô tin nhắn ([từng bước](../INSTALL.md#desktop-app-first-run)).

Trong terminal:

1. Commit hoặc stash công việc hiện tại, sau đó chạy `codewhale` từ thư mục gốc của kho git.
2. Trong terminal 0.10.6, dùng `/connect` để tự chọn nhà cung cấp đầu tiên hoặc mô hình cục bộ. Đổi nhà cung cấp bằng `/provider` hoặc `F3`, đổi mô hình bằng `/model`. Đăng nhập vào tài khoản Codewhale hiện có bằng `codewhale login` hoặc `/login`.
3. Nhập tác vụ:

```text
Fix the failing tests and explain what changed.
```

Khi được hỏi, hãy đọc kỹ thao tác. Nhấn `d` để xem chi tiết, `y` để cho phép một lần hoặc `n` để từ chối. Trong 0.10.6, `a` chọn quyền cho cuộc trò chuyện này. Nhấn `Enter` để xác nhận hoặc `Esc` để quay lại. Dùng `F6` hoặc `/view` để mở Agent View và tìm các cuộc trò chuyện, worker đang chờ bạn. Xem `/help` để biết các lệnh và phím tắt khác.

## Khả năng chính

- **Nhà cung cấp và mô hình cục bộ.** Anthropic, OpenAI, DeepSeek (mặc định `deepseek-flash` / V4.1 Flash; [chi tiết](../PROVIDERS.md#deepseek-v41-flash)), Google, Mistral, Moonshot, OpenRouter, xAI, các endpoint tương thích OpenAI, cùng các runtime cục bộ qua Ollama, vLLM hoặc SGLang. Dùng `/router` để thiết lập định tuyến cho `/model auto` và `/turn inspect` để xem độ trễ và chi phí. Xem [Nhà cung cấp](../PROVIDERS.md).
- **Biên nhận và hoàn tác:** `/receipts` (hoặc `codewhale receipts --last` sau khi thoát) ghi lại các tệp đã sửa, lệnh đã chạy, lời gọi web/MCP, agent con, phê duyệt và lỗi. `/undo` kiểm tra điểm khôi phục và từ chối ghi đè các chỉnh sửa về sau. Dùng `/undo select` để chọn điểm quay lại. `/restore` có thể ghi đè các chỉnh sửa về sau và yêu cầu `/trust on` hoặc Full Access. Xem [Biên nhận](../RECEIPTS.md).
- **Agent con, Fleet và quy trình:** Giữ mục tiêu xuyên nhiều lượt với `/goal`, giao việc cho [agent con](../SUBAGENTS.md), điều phối [Fleet](../FLEET.md) theo vai trò và mô hình, hoặc chạy [quy trình](../WORKFLOW_AUTHORING.md) lưu trong kho mã. Bạn phải xác nhận từng mục tiêu dài hạn do agent đề xuất, kể cả trong Full Access.
- **MCP, kỹ năng, hook và plugin:** Kết nối [máy chủ MCP](../MCP.md), [kỹ năng](../SKILLS.md), [plugin](../PLUGINS.md) và [hook](../HOOKS.md) vòng đời. Theo mặc định, `tool_search` tải lược đồ của các công cụ MCP khi cần để có thể gọi trực tiếp. Bạn có thể dùng `execute_tools` để gom nhiều lệnh gọi theo cùng quy tắc phê duyệt. [Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin) (macOS và bản xem trước cho Windows x64) luôn tắt cho đến khi bạn xem xét và bật lên. Mở `/plugin` để cài phiên bản ổn định mới nhất, xem xét quyền truy cập và bật hoặc tắt tiện ích. [Thiết lập và cập nhật](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **Tương thích trực tiếp:** Tự động đọc `AGENTS.md`. Bật đọc `CLAUDE.md`, `.cursorrules` hoặc `.github/copilot-instructions.md` qua `project_instruction_imports` trong [config.example.toml](../../config.example.toml). Nhập cấu hình và máy chủ MCP của Claude Code bằng `/import-claude`, hoặc cài plugin Claude Code (kỹ năng, lệnh, hồ sơ agent, MCP) và plugin DeepSeek Harness (DSH) bằng `/plugin install` ([chi tiết](../CLAUDE_PLUGIN_COMPAT.md)).

## Các cách chạy

| Lệnh | Mục đích |
| --- | --- |
| `codewhale` | Ứng dụng terminal tương tác |
| `codewhale exec "…"` | Trình chạy một tác vụ không giao diện cho script và CI ([hướng dẫn](../INSTALL.md#headless-scripts-ci); `--auto` dùng Full Access trừ khi bật sandbox) |
| `codewhale web` | Giao diện web cục bộ trên `127.0.0.1` ([hướng dẫn](../WEB.md)) |
| `codewhale review --pr N` | Đánh giá tham khảo PR GitHub; [thiết lập bot GitHub](../GITHUB_ACTION.md#set-up-your-own-bot) chạy bằng khóa của riêng bạn |
| `codewhale app-server --http` | [Runtime API](../RUNTIME_API.md) HTTP cục bộ cho luồng, sự kiện, phê duyệt và diff từng lượt |
| `codewhale serve --acp` | Agent Client Protocol qua stdio cho các trình soạn thảo như Zed |

Tất cả các điểm vào dùng chung một engine Rust ([kiến trúc](../ARCHITECTURE.md)). [Tiện ích mở rộng VS Code](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode) do cộng đồng duy trì ([mã nguồn](https://github.com/HengQuWorld/CodeWhale-VSCode)) kết nối tới cùng engine đó. Xem [ghi chú phát hành mới nhất](https://github.com/codewhale-hq/Codewhale/releases/latest) và [lộ trình](../ROADMAP.md) để biết trạng thái phát hành và ứng dụng desktop/cloud.

## Quyền, sandbox và quyền riêng tư

`Shift+Tab` chuyển đổi các chế độ quyền: **Ask → Accept Edits → Plan → Auto-Review → Full Access** (`Tab` chỉ dùng để hoàn thành lệnh). **Accept Edits** (mặc định) áp dụng sửa đổi tệp trong kho git và hỏi trước khi chạy lệnh. **Ask** hỏi trước khi sửa tệp hoặc chạy lệnh shell. **Plan** chỉ đọc. **Auto-Review** dùng quy tắc và mô hình đánh giá để duyệt lệnh thường lệ và chặn thao tác rủi ro cao. **Full Access** bỏ qua phê duyệt công cụ thông thường và tắt sandbox của hệ điều hành. Quy tắc kho mã và chính sách quản trị vẫn áp dụng. Xem [Chế độ](../MODES.md).

Trong Ask, Accept Edits và Auto-Review, lệnh chạy trong sandbox hệ điều hành khi có sẵn: Seatbelt trên macOS và bubblewrap trên Linux (Windows chưa có OS sandbox). Lệnh và phiên terminal trong sandbox không thể đọc đường dẫn thông tin xác thực như `~/.ssh`, `~/.aws` hoặc tệp `.env`. Chạy `/preview-request` để xem trước yêu cầu đã ẩn thông tin nhạy cảm trước khi gửi.

Khóa nhà cung cấp được lưu trên máy. Bạn có thể chọn khóa để chia sẻ với các phiên trên đám mây. Việc đăng nhập không tự chia sẻ khóa. Mô hình cục bộ không cần khóa. Khi có đơn giá, `/cost` và thanh dưới hiển thị chi phí phiên.

Dữ liệu đo từ xa tổng hợp được bật mặc định (phiên bản, hệ điều hành, độ dài/kết quả phiên, ID nhà cung cấp tích hợp, ID mô hình trong danh mục công khai tích hợp (mô hình tùy chỉnh, riêng tư hoặc cục bộ được ghi là `other`), tổng số token, số lần gọi/lỗi công cụ tích hợp và bộ đếm tính năng/lỗi; ID cài đặt ngẫu nhiên xoay vòng mỗi 90 ngày; không bao giờ gửi mã nguồn, prompt, hội thoại, tên mô hình tùy chỉnh/riêng tư, tên tệp/kho/nhánh, khóa hoặc địa chỉ IP). Dùng `codewhale config telemetry --show-pending` để xem báo cáo đang chờ gửi. Chạy lệnh sau để tắt báo cáo.

```bash
codewhale config set telemetry false
```

Khi khởi động, Codewhale cũng kiểm tra bản phát hành mới trên GitHub (`CODEWHALE_NO_UPDATE_CHECK=1` để bỏ qua) và khoảng mỗi giờ kiểm tra mô hình mới trên `codewhale.net`, hoặc trên `models.dev` khi trang đó không thể trả lời (`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` hoặc `[catalog] auto_refresh = false` để bỏ qua; tự động tắt trong CI và khi bật `DO_NOT_TRACK`). Chi tiết: [thứ tự ủy quyền](../AUTHORIZATION_ORDER.md), [sandbox](../SANDBOX.md) và [đo từ xa](../TELEMETRY.md).

## Tài liệu

Các hướng dẫn này dựa trên mã nguồn 0.10.6. So sánh kết quả `codewhale --version` với [bản phát hành công khai mới nhất](https://github.com/codewhale-hq/Codewhale/releases/latest).

| Bắt đầu tại đây | Tài liệu tham khảo |
| --- | --- |
| [Hướng dẫn người dùng](../GUIDE.md) | [Cấu hình](../CONFIGURATION.md) |
| [Cài đặt](../INSTALL.md) | [Kiến trúc](../ARCHITECTURE.md) |
| [Nhà cung cấp và mô hình cục bộ](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [Chế độ và quyền](../MODES.md) | [Viết plugin](../PLUGIN_AUTHORING.md) |
| [Phím tắt](../KEYBINDINGS.md) | [Biên nhận](../RECEIPTS.md) |
| [Đánh giá PR GitHub](../GITHUB_ACTION.md) | [Tất cả tài liệu](../README.md) |

## Đóng góp và giấy phép

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Bức tường người đóng góp Codewhale"></a>

[Bức tường người đóng góp](../CONTRIBUTORS.md) (`scripts/release/contributor-wall.py`) ghi nhận mã nguồn, commit đồng tác giả, PR kế thừa và báo cáo được ghi công. Báo lỗi và đề xuất tính năng tại [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose), đặt câu hỏi tại [Discussions](https://github.com/codewhale-hq/Codewhale/discussions), hướng dẫn đóng góp và bố cục kho nằm trong [CONTRIBUTING.md](../../CONTRIBUTING.md) ([cấu trúc dự án](../../CONTRIBUTING.md#project-structure)). Tham gia [Discord](https://discord.gg/37gfS3ksug) hoặc kết bạn `hunterbown` trên WeChat để vào nhóm Whale Brothers.

Codewhale khởi nguồn từ `deepseek-tui` và giữ tương thích ngược với cấu hình và phiên của dự án đó. Dự án được duy trì độc lập và không liên kết với DeepSeek hay bất kỳ nhà cung cấp mô hình nào khác.

Giấy phép [MIT](../../LICENSE). Thông báo bên thứ ba: [mã nguồn đi kèm](../../THIRD_PARTY_NOTICES.md) và [thiết kế tham khảo](../THIRD_PARTY_NOTICES.md).
