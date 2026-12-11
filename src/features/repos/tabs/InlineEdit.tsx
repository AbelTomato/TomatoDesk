import { useEffect, useState } from "react";

import { Input, Textarea } from "../../../components/ui";

/** 失焦保存的行内编辑；空值表示清除。 */
function InlineEdit({
  value,
  placeholder,
  multiline = false,
  onSave,
}: {
  value: string | null;
  placeholder: string;
  multiline?: boolean;
  onSave: (next: string) => Promise<void>;
}) {
  const [draft, setDraft] = useState(value ?? "");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setDraft(value ?? "");
  }, [value]);

  async function commit() {
    const next = draft.trim();
    if (next === (value ?? "") || saving) return;
    setSaving(true);
    try {
      await onSave(next);
    } finally {
      setSaving(false);
    }
  }

  return multiline ? (
    <Textarea
      value={draft}
      placeholder={placeholder}
      disabled={saving}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => void commit()}
    />
  ) : (
    <Input
      value={draft}
      placeholder={placeholder}
      disabled={saving}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => void commit()}
    />
  );
}

export default InlineEdit;
