# SwiftLink 2.5.0 · Windows x64

退出旧版，打开 SwiftLink-2.5.exe。勾选服务后可先检测，启动时重新检测并请求管理员权限。检测不会写入 hosts。最小化后常驻托盘，停止时撤销本程序的映射。强制结束后再次以管理员身份启动可清理遗留的 hosts 条目。

## Steam 社区

选择「是」启用 Rust HTTPS 反代。只监听 127.0.0.21:443，进程内使用 Tokio 和 rustls，不再启动 PowerShell。选择「否」沿用 TLS 透传。检测连接只检查公开首页，不验证登录功能。

反代会在本机解密社区请求，包括登录信息及 Cookie。出站按 steamstore-a.akamaihd.net 或 steambroadcast.akamaized.net 校验证书，入口的证书和首页特征不能独立证明 Steam 身份。建立上游连接失败时会尝试另一个入口，开始转发后不会重放请求。

仅用于 steamcommunity.com 的临时非 CA 证书会加入当前用户受信任根证书存储。私钥仅在内存中，有效期为一天，运行约 22 小时后申请续期，可能出现系统确认框。续期失败保留旧证书并在约半小时后重试。正常停止时删除本次证书。异常退出后，下一次以管理员身份启动会按记录的完整证书清理残留。也可在 certmgr.msc 中按组织 SwiftLink Community Session 检查残留证书。

## 资源与故障恢复

共 37 个固定域名，列表见 src/net.rs。Steam 商店保留本地透传，新增头像、图片、社区及商店静态资源域名。GitHub 增加 Gist、头像、附件、源码归档、LFS 和部分包服务。OneDrive 仅覆盖部分个人版网页接口，不包含所有租户和动态下载地址。

新增域名以 HTTPS HEAD 请求比较根路径的首字节时间。两轮均返回相同状态码、比默认解析快至少 20% 和 40 ms 才替换可用映射。默认连接连续失败而候选成功时也可替换。部分资源域名根路径返回 401、403、404，只作为连接计时依据。实际文件下载速度取决于内容、带宽与缓存。

首次约 45 秒后检查程序已写入的非回环地址，稳定后间隔逐渐增加至 10 分钟，失败后缩至 30 秒。每 5 秒检查本地 IPv4 出口地址，地址变化或系统恢复时清空 DNS 缓存并提前复检。相同内网地址换网可能无法及时识别。对已有映射，连续两次失败后重新解析，找到可用替代才更新。透传在新连接到来时重试，地址池五分钟后按需刷新。社区反代只在本轮首页检测通过的入口间切换。不会自动重启退出的程序。

## 本地缓存

域名对应的候选 IPv4 地址、本机出口地址和时间保存在 HKCU\Software\SwiftLink。已选地址 30 分钟内可复验，保留默认解析的资源在 10 分钟内可快速复查。公共 DNS 返回值按 30 至 600 秒的 TTL 缓存在内存中。延迟和失败惩罚用于进程内选址。该注册表项还临时保存证书公钥信息，私钥不会写入。请勿在反代运行中删除。

## 编译

使用 Windows x64 Rust 工具链运行 cargo build --release --locked。GNU 工具链需匹配的 C 编译器、ar、dlltool 以构建 ring 等依赖。cargo test --release -- --skip online 执行离线检查。分发时只需 EXE 和相应许可文件。检测、DNS 和后台探测使用 Rust 异步 HTTP 客户端，查询会发送到系统及 Google、Cloudflare、阿里公共 DNS。

## 第三方代码

src/wire.rs 摘自 [Baozi 的 doh.rs](https://github.com/Summe-rsnow/Baozi/blob/ee948fca035f8a81d171f8a621577cf3b918179e/src/accelerator/doh.rs)，保留 DNS 报文编解码和相关测试，适配 Rust 2021。许可见 [Apache 2.0](Baozi-LICENSE)。再分发请附带许可文件。
编译后运行 `python embed_icon.py target/release/swiftlink.exe` 嵌入图标。若配置了单独的构建目录，请传入实际 EXE 路径。

## 许可

本项目原创部分使用 [MITNC-1.1](LICENSE)；第三方代码按其原许可授权，详见上文。MITNC-1.1 允许商业使用，但对符合协议定义的受限方保留权利。

