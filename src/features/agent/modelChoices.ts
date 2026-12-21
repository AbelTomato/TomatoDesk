/** 模型选择器的选项兜底与占位文案。 */

/**
 * 网关离线时当前模型可能不在配置模型里：把当前值补进选项，保持原值可见。
 */
export function modelChoices(model: string, models: string[]): string[] {
  return model && !models.includes(model) ? [model, ...models] : models;
}

/** 没有任何可选模型时说「未配置模型」，否则空值代表跟随默认。 */
export function modelPlaceholder(models: string[]): string {
  return models.length === 0 ? "未配置模型" : "默认模型";
}
