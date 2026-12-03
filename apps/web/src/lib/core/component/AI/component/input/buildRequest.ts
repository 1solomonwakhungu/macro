import type {
  Attachment,
  ToolSet,
  WorkspaceModelId,
} from '@core/component/AI/types';
import type { ModelSpeed } from '../../constant/speed';

export type ChatSendInput = {
  content: string;
  model: WorkspaceModelId;
  speed?: ModelSpeed;
  attachments: Attachment[];
  toolset: ToolSet;
  metaKey?: boolean;
};
