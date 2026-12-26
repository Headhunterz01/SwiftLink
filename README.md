<p align="center">
  <img src="docs/logo.svg" width="96" height="96" alt="SwiftLink">
</p>

<h1 align="center">SwiftLink</h1>

<p align="center">Windows 单文件加速工具，改善 GitHub、Steam 社区与商店、OneDrive 网页的连接。</p>

<p align="center">
  <a href="https://github.com/Headhunterz01/SwiftLink/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/Headhunterz01/SwiftLink?label=Release&amp;color=2363df"></a>
  <a href="#快速上手"><img alt="Windows x64" src="https://img.shields.io/badge/Windows-x64-2363df"></a>
  <a href="Cargo.toml"><img alt="Rust 2021" src="https://img.shields.io/badge/Rust-2021-24292f?logo=rust"></a>
  <a href="src/http.rs"><img alt="Tokio 1" src="https://img.shields.io/badge/Tokio-1-24292f?logo=tokio"></a>
  <a href="src/community.rs"><img alt="rustls" src="https://img.shields.io/badge/TLS-rustls-157263"></a>
  <a href="LICENSE"><img alt="MITNC-1.1" src="https://img.shields.io/badge/License-MITNC--1.1-6554c0"></a>
</p>

<p align="center">
  <strong><a href="https://github.com/Headhunterz01/SwiftLink/releases/latest/download/SwiftLink.exe">下载 SwiftLink.exe</a></strong> ·
  <a href="https://github.com/Headhunterz01/SwiftLink/releases">版本记录</a> ·
  <a href="#常见问题">常见问题</a> ·
  <a href="#从源码构建">从源码构建</a>
</p>

## 快速上手

1. 退出旧版，运行 `SwiftLink.exe`。勾选需要的服务，点击 **检测连接** 查看地址和响应时间。这一步不会修改 `hosts`。
2. 点击 **启动加速**，允许管理员权限。SwiftLink 会重新检测，跳过已有的 `hosts` 映射。勾选 Steam 时，还需要选择社区连接方式。
3. 最小化到系统托盘即可保持运行。点击 **停止加速** 或正常退出，程序会移除自己写入的映射。

> [!WARNING]
> **Steam 社区弹窗怎么选？** 选「否」使用 TLS 透传，无需信任临时证书。选「是」启用 HTTPS 反向代理，SwiftLink 能在本机解密登录信息和 Cookie。上游校验的是 CDN 入口域名，首页检测通过也不能证明对端就是 Steam。涉及登录或交易时，建议选「否」。选「取消」会放弃本次启动。

## 支持范围

SwiftLink 使用本机网络，为所选服务检测候选地址。当前覆盖 [37 个固定域名](src/net.rs#L5-L43)。

| 服务 | 域名数 | 覆盖内容 |
| --- | ---: | --- |
| GitHub | 17 | 主站、API、Raw、Gist、头像、Release 附件、源码归档、LFS 和部分包服务 |
| Steam | 16 | 社区、商店、头像和静态资源。商店使用 TLS 透传，只有社区可选反代 |
| OneDrive | 4 | 个人版网页、短链接和部分文件接口。未覆盖所有租户和动态下载地址 |

## 常见问题

**为什么有些地址没有变化？**

默认连接可用时，SwiftLink 对静态资源等域名进行两轮 HTTPS HEAD 探测。候选地址要返回与默认地址相同的状态码，且两轮首字节时间都至少缩短 20% 和 40 毫秒，才会替换。默认连接连续失败时，也可以切换到可用的候选地址。

**检测很快，为什么下载还是慢？**

检测衡量的是收到首字节要多久。资源服务器的根路径可能返回 `401`、`403` 或 `404`，这些响应也能用于计时。大文件的持续下载速度还取决于带宽、缓存和具体文件。

**切换网络后需要重启吗？**

通常不用。程序每 5 秒检查本机 IPv4 出口地址，发现变化或从休眠中恢复时会清空 DNS 缓存并提前复检。如果换网前后内网地址相同，程序可能无法及时识别，可以停止后重新启动加速。

**强制退出后网站打不开怎么办？**

以管理员身份重新运行 SwiftLink，清理上次遗留的映射和临时证书。若仍需核对证书，可打开 `certmgr.msc`，在当前用户的受信任根证书中查找组织名 `SwiftLink Community Session`。

## 工作原理与本地数据

<details>
<summary>地址复检与故障恢复</summary>

首次复检约在启动 45 秒后进行，检查已写入的非回环地址。连接稳定时，间隔逐步延长至 10 分钟，失败时缩短到 30 秒。连续两次失败后重新解析，找到可用替代地址才更新映射。

TLS 透传在新连接到来时重试，地址池超过 5 分钟后按需刷新。社区反代只在本轮首页检测通过的入口之间切换，开始转发后不会重放请求。自动恢复仅在程序运行期间生效。

</details>

<details>
<summary>DNS 查询与本地缓存</summary>

程序会向系统解析器以及 Google、Cloudflare、阿里公共 DNS 查询域名。公共 DNS 结果在内存中缓存 30 至 600 秒。

`HKCU\Software\SwiftLink` 保存候选 IPv4 地址、本机出口地址和时间。已选地址在 30 分钟内可复验，保留默认解析的资源在 10 分钟内可快速复查。延迟与失败记录用于本次运行中的选址。

</details>

<details>
<summary>Steam 社区反代与证书生命周期</summary>

反代仅监听 `127.0.0.21:443`，通过 `steamstore-a.akamaihd.net` 或 `steambroadcast.akamaized.net` 转发请求。检测仅检查公开首页，不验证登录功能。

启用后，程序会将仅用于 `steamcommunity.com` 的非 CA 证书加入当前用户的受信任根证书存储。证书有效期为一天，私钥只保存在内存中。程序约在 22 小时后申请续期，可能出现系统确认框。续期失败时保留原证书，约 30 分钟后重试。

正常停止时，程序会尝试移除本次证书。注册表中临时保存的证书信息用于异常退出后的精确清理，请勿在反代运行时删除。

</details>

## 从源码构建

在 Windows x64 上安装 Rust 工具链，在仓库根目录运行以下命令。使用 GNU 工具链时，还需配套的 C 编译器、`ar` 和 `dlltool` 来构建 `ring` 等依赖。

```powershell
cargo test --release --locked -- --skip online
cargo build --release --locked
python embed_icon.py target/release/swiftlink.exe
```

第一条命令跳过在线测试。最后一步使用 Python 3 将应用图标嵌入 EXE。若设置了自定义构建目录，请将参数换成实际的 EXE 路径。

## 许可与引用

SwiftLink 原创部分采用 [MITNC-1.1](LICENSE)（[MIT + No Capture](https://github.com/the-shop/mitnc)）。该许可允许非受限方商业使用，对协议定义的受限方保留权利。第三方代码沿用各自的许可。

[DNS 报文编解码与测试](src/wire.rs) 改编自 Summe-rsnow 的 [Baozi · doh.rs](https://github.com/Summe-rsnow/Baozi/blob/ee948fca035f8a81d171f8a621577cf3b918179e/src/accelerator/doh.rs)，已适配 Rust 2021。再分发时请附带 [Apache License 2.0](Baozi-LICENSE) 及其他适用的许可文件。
