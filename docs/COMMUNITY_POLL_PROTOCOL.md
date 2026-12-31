# 社区投票协议与后端/数据库调整记录

客户端实现位于 [poll.rs](../native/crates/oly-gpui-app/src/poll.rs)。当前客户端已支持**同时展示多个投票**以及**单选 / 多选（多选也允许仅选 1 项）**，本文记录 `notice.json` 格式、`/api/vote` 请求体以及后端/数据库需要同步调整的要点。

---

## 1. `notice.json` 下发格式

拉取地址：`https://overlyrics.steedsha.cn/notice.json`

支持新格式 `"polls": [ ... ]`（数组，可同时下发多个投票，按 `id` 去重），同时向后兼容旧格式单对象 `"poll": { ... }`。

```json
{
  "polls": [
    {
      "id": "poll-2026-01",
      "enabled": true,
      "multiple": false,
      "title": "下个版本优先做什么？",
      "expiresAt": "2027-01-15T00:00:00Z",
      "submitUrl": "https://overlyrics.steedsha.cn/api/vote",
      "options": [
        { "id": "a", "label": "歌词编辑器" },
        { "id": "b", "label": "桌面歌词样式" }
      ]
    },
    {
      "id": "poll-2026-02",
      "enabled": true,
      "multiple": true,
      "maxSelect": 3,
      "title": "你平时主要用哪些播放器？",
      "expiresAt": "2027-01-15T00:00:00Z",
      "submitUrl": "https://overlyrics.steedsha.cn/api/vote",
      "options": [
        { "id": "apple", "label": "Apple Music" },
        { "id": "qq", "label": "QQ 音乐" },
        { "id": "netease", "label": "网易云音乐" },
        { "id": "spotify", "label": "Spotify" }
      ]
    }
  ]
}
```

### 字段说明与客户端校验规则
| 字段 | 类型 | 必填 | 说明 |
| :--- | :--- | :--- | :--- |
| `id` | `string` | 是 | 投票唯一 ID（同次下发按 `id` 去重） |
| `enabled` | `boolean` | 是 | 必须为 `true` 才展示 |
| `title` | `string` | 是 | 问题标题（多选时客户端自动在标题后附带 `（多选）` 或 `（多选，最多 N 项）`） |
| `submitUrl` | `string` | 是 | 必须为 `https://overlyrics.steedsha.cn` 下的 HTTPS 地址 |
| `multiple` | `boolean` | 否 | 默认 `false`（单选）；`true` 时为多选（允许选 1 项或多项） |
| `maxSelect` | `number` | 否 | 仅在 `multiple: true` 且 `>= 1` 时生效，限制最多可选几项；省略则不限 |
| `expiresAt` | `string \| number` | 否 | RFC3339 时间字符串或 Unix 秒时间戳；过期后客户端自动隐藏 |
| `options` | `Array<{id, label}>` | 是 | 有效选项最少 `2` 个，最多 `8` 个（超出会截断，重复 `id` 会去重） |

---

## 2. 客户端提交请求（`POST /api/vote`）

`Content-Type: application/json`

```json
{
  "pollId": "poll-2026-02",
  "optionId": "apple",
  "optionIds": ["apple", "qq"],
  "voterId": "xxxxxxxx-xxxx-4xxx-xxxx-xxxxxxxxxxxx"
}
```

- `optionIds`：本次选中的所有选项 ID 数组（单选时长度为 1；多选时长度为 `1..=N`）。
- `optionId`：始终附带 `optionIds[0]`，仅用于兼容旧单选客户端/旧后端。
- `voterId`：客户端本地生成的随机 UUID v4，不含硬件或账号信息。
- **响应约定**：HTTP 2xx 且响应 JSON 不含 `"ok": false` 即视为成功。

---

## 3. 后端与数据库调整要点

如果旧库表是按 `(poll_id, voter_id)` 存单列 `option_id`，升级支持多选时建议二选一：

### 方案 A（推荐）：拆为「投票记录表」+「选项明细表」或复合唯一键
- **防重复提交**：保留 `poll_voters(poll_id, voter_id, created_at)`（主键 `(poll_id, voter_id)`），确保同一 `voterId` 对同一 `pollId` 只能提交一次（不能分两次提交刷多选）。
- **明细计票**：`poll_vote_items(poll_id, voter_id, option_id)`（主键 `(poll_id, voter_id, option_id)`），提交时在一个事务内：
  1. 先读取 `optionIds`（若旧版客户端未传 `optionIds`，则回退 `[optionId]`），去重并过滤空值。
  2. 校验投票配置：单选强制 `optionIds.length === 1`；多选强制 `1 <= optionIds.length <= maxSelect`（若有上限），且每个 `optionId` 均属于该投票的合法选项。
  3. 插入 `poll_voters`（冲突则直接返回已投票/拒绝），再批量插入 `poll_vote_items`。
- **统计查询**：`SELECT option_id, COUNT(*) FROM poll_vote_items WHERE poll_id = ? GROUP BY option_id;`

### 方案 B（最简改动）：单表 JSON 列
- 若不想拆表，可把原 `votes(poll_id, voter_id, option_id, created_at)` 的 `option_id` 扩展或新增 `option_ids TEXT`（存 JSON 数组字符串），主键仍为 `(poll_id, voter_id)`，统计时按 JSON 展开聚合。

---

## 4. 客户端本地配置持久化

保存在用户配置 `config.json` 的 `/poll` 下：
- `/poll/voterId`：本地 UUID v4。
- `/poll/votedPolls/<pollId>`：单选存字符串（如 `"a"`），多选存字符串数组（如 `["apple", "qq"]`），客户端读取时两者均兼容。
