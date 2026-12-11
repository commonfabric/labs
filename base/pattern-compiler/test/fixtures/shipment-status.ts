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
interface Scan {
  tracking: string;
  marker: string;
}
interface View {
  shipments: { tracking: string; label: string }[];
  update: Verb<Update>;
  scan: Verb<Scan>;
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

const scan = handler<Scan, State>(({ tracking, marker }, { shipments }) => {
  switch (marker.trim()) {
    case "loaded":
    case "sorted":
      shipments.putKey(tracking, { status: "in-transit" });
      break;
    case "delivered":
      shipments.putKey(tracking, { status: "delivered" });
      break;
    case "remove":
      shipments.deleteKey(tracking);
      break;
    default:
      throw new Error("Unrecognized scan");
  }
});

export default pattern<State, View>(({ shipments }) => ({
  shipments: shipments.toSorted(compareRowKeys).map((shipment) => ({
    tracking: rowKey(shipment),
    label: shipmentLabel(shipment.status),
  })),
  update: update({ shipments }),
  scan: scan({ shipments }),
}));
