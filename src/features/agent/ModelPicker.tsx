/**
 * 对话页的模型选择器：模型选项兜底、占位文案与流式禁用属于对话特性，
 * 弹层、键盘与无障碍交互复用 `components/ui` 的通用 `Dropdown`。
 */

import { Dropdown } from "../../components/ui";
import { modelChoices, modelPlaceholder } from "./modelChoices";

interface ModelPickerProps {
  model: string;
  models: string[];
  disabled: boolean;
  streaming: boolean;
  onChange: (model: string) => void;
}

function ModelPicker({ model, models, disabled, streaming, onChange }: ModelPickerProps) {
  const choices = modelChoices(model, models);

  return (
    <Dropdown
      aria-label="对话模型"
      title="切换模型只影响之后的回复"
      variant="text"
      placement="top"
      align="end"
      showChevron={false}
      className="max-w-56"
      menuClassName="w-60"
      value={model}
      placeholder={modelPlaceholder(models)}
      disabled={disabled || streaming || models.length === 0}
      options={choices.map((name) => ({ value: name, label: name }))}
      onChange={onChange}
    />
  );
}

export default ModelPicker;
