# tools/ — 构建与验收脚本

日常开发只需要前两个；两个都从脚本自身位置推导项目根目录，任意工作目录下都能跑。

| 脚本 | 作用 | 依赖 |
|------|------|------|
| `build-ui.py` | 生成 `crates/jlc-gui/ui/index.html`（页面模板 + 内联 CSS） | 仅 Python |
| `build-icons.py` | 由 `icons/mechrevo-favicon.ico` 生成 `icon.png` / `icon.ico` / `tray*.png` | Pillow |
| `build-css.py` | 重新编译 `ui-src/tailwind.css`（**仅当页面新增 class 时**才需要） | Node + `@tailwindcss/cli` |
| `finalize-exe.py` | 改写 exe 的「文件说明」（产品名与描述需要不同时用） | 仅 Python |
| `shoot-gui.py` | 启动 `dist/jlc-gui.exe` 并截图，用于真机验收 | Pillow |

## 页面与样式的分工

```
crates/jlc-gui/ui-src/src.css        Tailwind 源（@theme token + 组件类）
crates/jlc-gui/ui-src/tailwind.css   编译产物（已入库，只含用到的 class）
crates/jlc-gui/ui/index.html         生成物（由 build-ui.py 写出，不要手改）
```

`build-ui.py` 只是把 `tailwind.css` 内联进 `<style>`，**不调用 Node**，所以改布局/文案/JS
时只需 `python tools/build-ui.py` 再重新构建 exe。

新增 Tailwind 工具类时：

```bash
cd crates/jlc-gui/ui-src && npm i -D @tailwindcss/cli   # 一次性
python tools/build-css.py                                # 重新生成 tailwind.css
python tools/build-ui.py
```

`src.css` 里的 `@source "../ui/index.html"` 决定扫描范围——Tailwind v4 只把页面里实际
用到的 class 编进产物。

## 重新构建并发布

```bash
cargo build --release -p jlc-gui
copy target\release\jlc-gui.exe dist\
python tools\finalize-exe.py dist\jlc-gui.exe   # 让「文件说明」显示为 蛟龙控制中心
```

`finalize-exe.py` 只改 `FileDescription`：`tauri-build` 把产品名和文件说明都取
`productName`，而这里需要「名称 = MRID6 Control Center、描述 = 蛟龙控制中心」。

> 改了 `icons/` 里的图标后，`cargo build` 不一定重新嵌入 exe 资源（tauri-build 会缓存）。
> 可靠做法：`cargo clean -p jlc-gui` 后再构建。
