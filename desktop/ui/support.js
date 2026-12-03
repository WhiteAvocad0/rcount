// Which cameras RCount Desktop can read, and how precisely.
//
// USB facts live here (they are desktop knowledge). Whether a model's photos
// hold the count comes from the shared parser (photoCountSupport), so this
// list cannot drift from what the photo route actually reads.
//
// usb: 'exact' | 'rounded' | 'none'
// usbTested: confirmed with RCount on a real camera (otherwise: expected from
//   published research — libgphoto2, DIRE Studio, Canon CCAPI behaviour).

const R = (name, usbTested = false) => ({ name, model: `Canon ${name}`, usb: 'rounded', usbTested });

export const CAMERA_GROUPS = [
  {
    key: 'mirrorless',
    rows: [
      R('EOS R5', true),
      R('EOS R6'), R('EOS R6 Mark II'), R('EOS R3'), R('EOS R7'), R('EOS R8'),
      R('EOS R10'), R('EOS R50'), R('EOS R100'), R('EOS RP'),
      R('EOS R'), R('EOS R5 C'), R('EOS R50 V'),
      R('EOS R5 Mark II'), R('EOS R1'), R('EOS R6 Mark III'),
    ],
  },
  {
    key: 'dslr',
    rows: [
      { name: 'EOS 5D Mark III', model: 'Canon EOS 5D Mark III', usb: 'exact', usbTested: false },
      { labelKey: 'cams.row.digic45', model: 'Canon EOS 6D', usb: 'exact', usbTested: false },
      { labelKey: 'cams.row.digic6', model: 'Canon EOS 5D Mark IV', usb: 'none', usbTested: false },
    ],
  },
];

/** One display row: USB, photo and best-available result. */
export function supportRow(row, models) {
  const p = models && models.photoCountSupport ? models.photoCountSupport(row.model) : { status: 'unknown' };
  const photo = p.status; // 'yes' | 'no' | 'unknown'
  const photoTested = p.status === 'yes' && p.tested === true;
  const best = row.usb === 'exact' || photo === 'yes' ? 'exact' : row.usb === 'rounded' ? 'rounded' : 'none';
  return { ...row, photo, photoTested, best };
}
