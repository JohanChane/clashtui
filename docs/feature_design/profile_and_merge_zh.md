# 配置合并与 Profile 管理设计

## 配置合并设计

### Mihomo：递归深合并覆盖

使用 `mihomo/core_override_config.yaml` 与 Profile 做递归深合并（Mapping 递归合并、Sequence 整体替换、标量直接覆盖），既可局部覆盖 `tun` / `dns` 等嵌套段，又不会误删 Profile 其余字段；文件不存在时跳过合并直接使用 Profile 原文。

### sing-box：递归深合并

sing-box 顶层字段耦合度高（如仅覆盖 `inbounds` 时需保留 Profile 的 `route`/`dns`/`outbounds`），因此由 ClashTui 自行实现递归深合并，不依赖外部 `sing-box merge` 命令（避免外部版本兼容问题，逻辑完全可控）。

合并规则：
- **对象（object）**：递归合并。override 中存在的 key 覆盖 Profile 对应值，Profile 独有的 key 保留。
- **数组（array）**：整体替换。override 数组完全替换 Profile 对应数组，与 GUI.for.SingBox 行为一致，语义明确且可避免拼出重复 `inbounds`。
- **标量（string / number / bool / null）**：直接覆盖。

选择 Profile 时触发合并：
1. 读取 `sing-box/profiles/<profile_name>.json` 作为 base。
2. 读取 `sing-box/core_override_config.json` 作为 overlay；文件不存在则跳过合并，直接使用 Profile 原文。
3. 将 overlay 递归深合并到 base，写入目标 `config_path`，随后重载 Core 服务。

`core_override_config.json` 使用标准 sing-box JSON 语法（直接对照官方文档即可），只需写出要覆盖的字段。例如仅覆盖 `inbounds`、`experimental` 和 `log`：

```json
{
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:9090",
      "secret": ""
    }
  },
  "inbounds": [
    {
      "type": "mixed",
      "tag": "mixed-in",
      "listen": "127.0.0.1",
      "listen_port": 7890
    },
    {
      "type": "tun",
      "tag": "tun-in",
      "stack": "gvisor",
      "auto_route": true,
      "address": ["172.19.0.1/30"]
    }
  ],
  "log": {
    "level": "info"
  }
}
```

合并示例：

```
profile.json:                           core_override_config.json:
{                                       {
  "inbounds": [                           "inbounds": [
    {"type":"mixed","listen_port":12345},   {"type":"mixed","listen_port":20122},
    {"type":"http","listen_port":8080}      {"type":"tun","stack":"gvisor"}
  ],                                      ],
  "route": { "rules": [...],              "log": { "level": "debug" }
    "final": "entry" },                  }
  "experimental": {
    "clash_api": {
      "external_controller": "0.0.0.0:9090"
    }
  }
}
                        ↓ 递归深合并 ↓
结果 (config.json):
{
  "inbounds": [                           ← 数组整体替换
    {"type":"mixed","listen_port":20122},
    {"type":"tun","stack":"gvisor"}
  ],
  "route": { "rules": [...],              ← 对象保留（override 未涉及）
    "final": "entry"
  },
  "experimental": {                       ← 对象递归合并
    "clash_api": {
      "external_controller": "127.0.0.1:9090",  ← 标量覆盖
      "secret": ""                              ← 新增
    }
  },
  "log": { "level": "debug" }            ← 新增
}
```

## Profile 管理设计

`clashtui.db` 中每个内核段下的 `profiles` 记录三类 `kind` 元数据（`sing-box` 段结构相同）：

```yaml
mihomo:
  cur_profile: my
  profiles:
    my:
      kind: !Url https://example.com
      no_pp: false
      update_with_proxy: false
    local_cfg:
      kind: !File
      no_pp: false
      update_with_proxy: false
    generic_tpl.yaml.tpl:   # Template Profile 名称以 `.tpl` 结尾
      kind: !Template
        template: generic_tpl.yaml
      no_pp: false
      update_with_proxy: false
```

关键约定与操作：
- **文件映射与原始性**：按名称对应 `profiles/<profile_name>.{yaml | json}`。Profile 不支持重命名（改名需删除后重新导入）。`profiles/` 下始终保存原始文件，不受 `no_pp`、`update_with_proxy` 等选项影响。
- **导入（File / Url）**：输入文件路径记为 `File`，输入 URL 记为 `Url`。
- **更新（File / Url / Template）**：`Url` 类型按 `update_with_proxy` 决定是否走当前核心本地代理拉取最新内容，并行下载引用的网络资源（Mihomo 的 `proxy-providers`/`rule-providers`，或 sing-box 的远程 `rule_set` 及订阅节点缓存）到 Core 配置目录对应路径；单条资源拉取失败时，若本地已有合法缓存则带 `WARN (using cached copy)` 告警回退复用，无合法缓存则直接报错终止且不覆盖原 Profile 文件。双核在由模板生成 Profile 时均会将当时的 `clashtui.proxy_provider_groups` 快照记入 `profiles/<name>`：Mihomo 模板 Profile 更新时刷新对应 provider 缓存文件，sing-box 模板 Profile 更新时刷新订阅节点缓存并重展开模板 JSON。
- **选择（File / Url / Template）**：Mihomo 仅补齐缺失的网络资源缓存（不重复全量下载已有缓存），再按上方配置合并流程先校验配置、原子写入目标配置并仅在服务在线时重载核心。
- **不走 API 更新的原因**：Clash API 的 Profile 更新接口无返回值，无法获知更新结果及需同步的资源，由 ClashTui 自行更新体验更可控。
- **默认资源路径兼容**：Mihomo 的 `proxy-providers` 和 `rule-providers` 未指定 `path` 时默认路径为 `proxies/<url 的 md5>`；sing-box 无 `path` 的远程 `rule_set` 按格式与哈希映射到独立缓存路径，避免同名覆盖。
