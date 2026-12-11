import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Shipment {
  status: string;
}
interface State {
  shipments: PerSpace<LocalRelation<Shipment, "writer">>;
}
interface Update {
  tracking: string;
  cancelled: boolean;
  delivered: boolean;
}
interface View {
  shipments: { tracking: string; label: string }[];
  update: Verb<Update>;
}

const shipmentStatus = (cancelled: boolean, delivered: boolean): string => {
  if (cancelled) return "cancelled";
  if (delivered) {
    return "delivered";
  } else {
    return "in-transit";
  }
};

function shipmentLabel(status: string): string {
  switch (status) {
    case "cancelled":
      return "Cancelled";
    case "delivered":
      return "Delivered";
    default:
      return "In transit";
  }
}

const update = handler<Update, State>(
  ({ tracking: key, cancelled, delivered }, { shipments }) => {
    shipments.putKey(key, { status: shipmentStatus(cancelled, delivered) });
  },
);

export default pattern<State, View>(({ shipments }) => ({
  shipments: shipments.toSorted(compareRowKeys).map((shipment) => ({
    tracking: rowKey(shipment),
    label: shipmentLabel(shipment.status),
  })),
  update: update({ shipments }),
}));
