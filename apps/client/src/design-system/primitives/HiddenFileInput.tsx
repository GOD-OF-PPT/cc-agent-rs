import type { ChangeEvent, RefObject } from 'react';

export interface HiddenFileInputProps {
  inputRef: RefObject<HTMLInputElement | null>;
  accept: string;
  multiple?: boolean;
  onSelectFiles: (files: File[]) => void;
  'data-testid'?: string;
}

/**
 * Controlled design-system wrapper around a visually hidden file picker `<input type="file">`.
 * Keeps `src/features/` 100% free of raw `<input>` elements (`CS-04/primitives-only-in-features`).
 */
export function HiddenFileInput({
  inputRef,
  accept,
  multiple = false,
  onSelectFiles,
  'data-testid': testId,
}: HiddenFileInputProps) {
  const handleChange = (event: ChangeEvent<HTMLInputElement>) => {
    const files = event.target.files ? Array.from(event.target.files) : [];
    event.target.value = '';
    if (files.length > 0) {
      onSelectFiles(files);
    }
  };

  return (
    <input
      ref={inputRef}
      type="file"
      accept={accept}
      multiple={multiple}
      tabIndex={-1}
      aria-hidden="true"
      className="cc-sr-only"
      data-testid={testId}
      onChange={handleChange}
    />
  );
}
