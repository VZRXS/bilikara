# 缓存下载实验台

在 Linux 独立网络命名空间内运行真实 HTTP 服务端和下载客户端。需要已安装的 Rust 依赖、Python 3、iproute2 和创建用户及网络命名空间的权限。实验台不进入产品构建。

[下载规则与复现步骤](TAKEOVER.md)使用 `build-cache.sh` 在临时副本接入原生缓存入口。直接构建本目录的客户端调用公开下载接口，两者用途不同。服务端按偏移和种子生成内容，客户端下载后逐字节验证，验证时间单列。

在本目录检查实验台和计划。

```sh
cargo test --locked
python3 -B -m unittest discover -s tests
bash run-in-netns.sh matrices/adaptive.json --dry-run
```

原始记录保存在忽略的 `results/` 下。[本次对照](TAKEOVER.results.zh.md)列出每组耗时与请求数。

改动之前的分析见[评审报告](REPORT.zh.md)，开头列出后来在真实服务器上测出的不同结论。
