//! Lets the program start on Linux systems with glibc 2.35 and later. The C library of the build
//! PC offers newer versions of these functions, and the program would then demand that library.
//! Defined here, they are found before the C library's, and use its older 64-bit functions.
#![allow(clippy::missing_safety_doc)]

macro_rules! forward {
    ($($name:ident => $wide:ident($($x:ident),+);)+) => {
        unsafe extern "C" { $(fn $wide($($x: f64),+) -> f64;)+ }
        $(
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($x: f32),+) -> f32 {
                // SAFETY: a plain mathematical function of the C library.
                unsafe { $wide($(f64::from($x)),+) as f32 }
            }
        )+
    };
}

forward! {
    acosf => acos(x);
    acoshf => acosh(x);
    asinf => asin(x);
    atan2f => atan2(y, x);
    coshf => cosh(x);
    sinhf => sinh(x);
}
