/**
 * 失败 code → 用户能据此判断动作的一句话。
 *
 * 真源在后端（`application/agent/failure.rs`、`infrastructure/agent/acp/error.rs`、
 * `infrastructure/agent/drivers/mod.rs`）。这里只做「五类用户处境」的归类，
 * 每类一句话，**不允许两个 code 落到同一句话上**——文案重复等于分类没做，
 * 用户看到的还是「出错了」。
 *
 * | 用户处境     | code                                                        | 下一步                |
 * | ------------ | ----------------------------------------------------------- | --------------------- |
 * | harness 没装 | spawn_failed、invalid_provider、unsupported_harness          | 去设置页指定路径/换 Agent |
 * | 起不来       | handshake_failed、protocol_error、harness_exited、missing_config、harness_config_missing、mcp_startup_failed | 看详情/重试           |
 * | 网关没起     | gateway_not_ready                                            | 启动网关              |
 * | 上游不通     | llm_unreachable、llm_auth_failed、llm_rate_limited           | 检查上游地址与密钥    |
 * | 超时 / 取消  | timeout、cancelled、interrupted_by_restart、request_rejected | 重试或继续等          |
 * | 功能关闭     | agent_disabled                                              | 去设置页打开总开关    |
 */

const failureLabels: Record<string, string> = {
  // harness 没装 / 类型不支持
  spawn_failed: "无法启动后端：未安装或路径不对",
  invalid_provider: "该 Agent 的配置不可用（命令或参数为空）",
  unsupported_harness: "该 Agent 类型暂不支持",
  // 装上了但起不来
  handshake_failed: "后端握手失败，可能版本不兼容",
  protocol_error: "后端返回了无法解析的内容",
  harness_exited: "后端进程中途退出",
  missing_config: "启动参数不完整（缺模型或网关信息）",
  harness_config_missing: "后端配置缺失",
  mcp_startup_failed: "数据面启动失败",
  // 网关
  gateway_not_ready: "网关未就绪：先到设置页启动网关",
  // 上游
  llm_unreachable: "渠道请求失败：上游不可达或密钥被拒",
  llm_auth_failed: "渠道鉴权失败：检查密钥与额度",
  llm_rate_limited: "渠道限流：稍后重试",
  // 时间与中断
  timeout: "后端响应超时",
  cancelled: "已停止",
  interrupted_by_restart: "上次回复被中断（应用重启）",
  request_rejected: "harness 拒绝了请求（参数不符合契约）",
  // 本地问题
  invalid_request: "请求无效：消息为空或该 Agent 已禁用",
  not_found: "目标已不存在（可能已被删除）",
  database_error: "本地数据库读写失败",
  // 总开关：不是故障，是用户自己关的
  agent_disabled: "对话 Agent 已关闭：到设置页的「对话 Agent」重新打开",
};

/** 已知 code 一定有文案；未知 code 原样显示，方便报 bug，绝不吞掉。 */
export function failureLabel(code: string | null | undefined): string {
  if (!code) return "生成失败";
  return failureLabels[code] ?? code;
}

export const knownFailureCodes = Object.keys(failureLabels);
