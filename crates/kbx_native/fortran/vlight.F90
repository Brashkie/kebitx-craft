! Smooth light and ambient occlusion at the 4 corners of a face.
!
! A corner mixes the light of the cell in front of the face with the cells
! beside it and the one across, where they are open. The 9 cells around the
! front cell are read once for all 4 corners. How many count (n, besides
! the front) is also the corner's AO level, so the brightness is a table
! lookup of n * 61 + the light summed: no floats, the same bytes.
!
! Fortran won language-competition round 26, tied with Rust (within 1-2 %);
! ASM within 6 %, Zig 14 %, C 26 %. All of them with this formula are x5 over
! the Zig it replaced.

subroutine vertex_light(g, fx, fy, fz, ua, va, out) bind(C, name="kbx_vertex_light")
  use iso_c_binding, only: c_ptr, c_f_pointer, c_int8_t, c_int32_t, c_intptr_t
  implicit none
  ! The region (48 x 128 x 48 cells, x fastest), which blocks occlude, and
  ! the brightness table.
  type, bind(C) :: ctx
    type(c_ptr) :: blocks, sky, blk, occludes, table
  end type
  type(ctx), intent(in) :: g
  ! The front cell, and the axes along the face (0 x, 1 y, 2 z).
  integer(c_int32_t), value :: fx, fy, fz, ua, va
  ! Sky brightness of the 4 corners, then block brightness.
  integer(c_int8_t), intent(out) :: out(0:7)

  integer, parameter :: VOL = 48 * 128 * 48
  ! Steps along x, y and z; for each corner, the cells beside and across.
  integer(c_intptr_t), parameter :: STRIDE(0:2) = [1_c_intptr_t, 2304_c_intptr_t, 48_c_intptr_t]
  integer, parameter :: K1(0:3) = [3, 5, 5, 3], K2(0:3) = [1, 1, 7, 7], KC(0:3) = [0, 2, 8, 6]
  integer(c_int8_t), pointer :: blocks(:), sky(:), blk(:), occludes(:), table(:)
  integer(c_intptr_t) :: base, su, sv, p
  integer :: o(0:8), s(0:8), b(0:8), du, dv, k, y, yu, yv, c, o1, o2, oc, m1, m2, mc, n

  call c_f_pointer(g%blocks, blocks, [VOL])
  call c_f_pointer(g%sky, sky, [VOL])
  call c_f_pointer(g%blk, blk, [VOL])
  call c_f_pointer(g%occludes, occludes, [256])
  call c_f_pointer(g%table, table, [244])
  base = (int(fy, c_intptr_t) * 48 + fz) * 48 + fx + 1
  su = STRIDE(ua)
  sv = STRIDE(va)
  yu = merge(1, 0, ua == 1)
  yv = merge(1, 0, va == 1)
  ! Cell k = (dv + 1) * 3 + du + 1. Below the world is bedrock, above it sky.
  do dv = -1, 1
    do du = -1, 1
      k = (dv + 1) * 3 + du + 1
      y = fy + du * yu + dv * yv
      if (y >= 0 .and. y < 128) then
        p = base + du * su + dv * sv
        o(k) = occludes(iand(int(blocks(p)), 255) + 1)
        s(k) = iand(int(sky(p)), 255)
        b(k) = iand(int(blk(p)), 255)
      else if (y < 0) then
        o(k) = 1; s(k) = 0; b(k) = 0
      else
        o(k) = 0; s(k) = 15; b(k) = 0
      end if
    end do
  end do
  do c = 0, 3
    o1 = o(K1(c)); o2 = o(K2(c)); oc = o(KC(c))
    ! The cell across counts if open and not shut off by both sides.
    m1 = 1 - o1
    m2 = 1 - o2
    mc = iand(1 - oc, 1 - iand(o1, o2))
    n = (m1 + m2 + mc) * 61 + 1
    out(c) = table(n + s(4) + m1 * s(K1(c)) + m2 * s(K2(c)) + mc * s(KC(c)))
    out(4 + c) = table(n + b(4) + m1 * b(K1(c)) + m2 * b(K2(c)) + mc * b(KC(c)))
  end do
end subroutine
