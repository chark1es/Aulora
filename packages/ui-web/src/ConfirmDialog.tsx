import { Button } from "./Button";
import { Modal } from "./Modal";

export interface ConfirmDialogProps {
  readonly open: boolean;
  readonly onClose: () => void;
  readonly title: string;
  readonly description?: string;
  readonly confirmLabel: string;
  readonly cancelLabel?: string;
  readonly variant?: "primary" | "danger";
  readonly onConfirm: () => void;
}

/** The confirm action carries the tone. The title explains the decision. */
export function ConfirmDialog(props: ConfirmDialogProps) {
  const {
    open,
    onClose,
    title,
    description,
    confirmLabel,
    cancelLabel = "Cancel",
    variant = "primary",
    onConfirm,
  } = props;
  return (
    <Modal
      open={open}
      onClose={onClose}
      size="sm"
      label={title}
      title={title}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {cancelLabel}
          </Button>
          <Button variant={variant} onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      {description !== undefined ? (
        <p className="text-[14px] leading-relaxed text-text-muted">{description}</p>
      ) : null}
    </Modal>
  );
}
