# 配置合并与 Profile 管理设计

## 配置合并设计

### Mihomo：顶层 key 覆盖

用 `basic_core_config` 的顶层 key 直接替换 Profile 的同名顶层 key。Mihomo 顶层字段耦合度低，按顶层替换不易互相污染。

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
    {"type":"mixed","port":12345},          {"type":"mixed","port":20122},
    {"type":"http","port":8080}             {"type":"tun","stack":"gvisor"}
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
    {"type":"mixed","port":20122},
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

Profile 元数据保存在 `clashtui.db`：

```yaml
mihomo_cur_profile: my
singbox_cur_profile: johan
mihomo_profiles:
  my:
    dtype: !Url https://example.com
    no_pp: false
  file:
    dtype: !File
    no_pp: false
  template:
    dtype: !Template
    no_pp: false
  common_tpl.yaml.tpl:    # Template Profile 名称以 `.tpl` 结尾
    dtype: !Template
      template: common_tpl.yaml
        proxy_provider_group:
          pvd:
            foo_pvd: https://example.com
            bar_pvd: https://example.com
    no_pp: false
singbox_profiles:
  my:
    dtype: !Url https://example.com
    no_pp: false
  file:
    dtype: !File
    no_pp: false
  template:
    dtype: !Template
    no_pp: false
  common_tpl.json.tpl:    # Template Profile 名称以 `.tpl` 结尾
    dtype: !Template
      template: common_tpl.json
        proxy_provider_group:
          pvd:
            foo_pvd: https://example.com
            bar_pvd: https://example.com
    no_pp: false
```

关键约定与操作：
- **文件映射与原始性**：按名称对应 `profiles/<profile_name>.{yaml | json}`。Profile 不支持重命名（改名需删除后重新导入）。`profiles/` 下始终保存原始文件，不受 `no_pp` 等选项影响。
- **导入（File / Url）**：输入文件路径记为 `File`，输入 URL 记为 `Url`。
- **更新（File / Url）**：`Url` 类型先拉取最新内容，确保文件存入 `profiles/`，再解析其中的网络资源（`proxy-providers`、`rule-providers`）下载到 Core 配置目录对应路径。
- **选择（File / Url）**：按上方配置合并流程写入目标配置并重载服务。
- **不走 API 更新的原因**：Clash API 的 Profile 更新接口无返回值，无法获知更新结果及需同步的资源，由 ClashTui 自行更新体验更可控。
- **Mihomo 默认路径兼容**：Mihomo 的 `proxy-providers` 和 `rule-providers` 未指定 `path` 时，默认路径为 `proxies/<url 的 md5 的值>`，ClashTui 需兼容该规则。
